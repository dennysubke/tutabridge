mod auth;
mod backup;
#[cfg(test)]
mod fixture;
mod mail;

use auth::Owner;
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderValue, StatusCode as Code},
    middleware,
    response::{sse::Event, IntoResponse, Response, Sse},
    routing::{get, post},
    Extension, Json, Router,
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rand::{distributions::Alphanumeric, rngs::OsRng, Rng};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpListener,
    sync::{broadcast, Mutex},
};
use zeroize::Zeroizing;

type App = Arc<Service>;
struct Service {
    root: PathBuf,
    origin: String,
    host: String,
    imap: u16,
    smtp: u16,
    proxy: bool,
    admin: Zeroizing<String>,
    auth: Mutex<auth::Auth>,
    mail: Mutex<mail::Mail>,
    events: broadcast::Sender<Option<Value>>,
    #[cfg(test)]
    fixture: bool,
}
impl Service {
    fn notify(&self) {
        let _ = self.events.send(None);
    }
}

fn random() -> String {
    OsRng
        .sample_iter(Alphanumeric)
        .take(48)
        .map(char::from)
        .collect()
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

async fn events(State(app): State<App>, Extension(Owner(sid)): Extension<Owner>) -> Response {
    let rx = app.events.subscribe();
    let stream = futures_util::stream::unfold(
        (app, sid, rx, true),
        |(app, sid, mut rx, first)| async move {
            let activity = if first {
                None
            } else {
                tokio::time::timeout(Duration::from_secs(5), rx.recv())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
            };
            if !app.auth.lock().await.valid(&sid) {
                return None;
            }
            let state = mail::snapshot(&app, &sid).await;
            let item =
                Event::default().data(json!({"state":state,"activity":activity}).to_string());
            Some((Ok::<_, Infallible>(item), (app, sid, rx, false)))
        },
    );
    ([("x-accel-buffering", "no")], Sse::new(stream)).into_response()
}

async fn certificate(State(app): State<App>) -> Result<Response, Code> {
    let pem = tokio::fs::read(app.root.join("config/tutabridge/ca.pem"))
        .await
        .map_err(|_| Code::NOT_FOUND)?;
    Ok((
        [
            ("content-type", "application/x-x509-ca-cert"),
            (
                "content-disposition",
                "attachment; filename=tutabridge-ca.crt",
            ),
        ],
        pem,
    )
        .into_response())
}

async fn asset(uri: axum::http::Uri) -> Result<Response, Code> {
    let name = match uri.path() {
        "/" => "web.html",
        "/favicon.png" => "favicon.png",
        path if path.starts_with("/assets/")
            && path[8..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) =>
        {
            &path[1..]
        }
        _ => return Err(Code::NOT_FOUND),
    };
    let kind = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        _ => return Err(Code::NOT_FOUND),
    };
    let root = env::var("TB_UI").unwrap_or("/opt/tutabridge/ui".into());
    let bytes = tokio::fs::read(Path::new(&root).join(name))
        .await
        .map_err(|_| Code::NOT_FOUND)?;
    Ok(([("content-type", kind)], bytes).into_response())
}

fn routes(app: App) -> Router {
    let api = Router::new()
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/session", get(auth::session))
        .route("/api/renew", post(|| async { Code::NO_CONTENT }))
        .route(
            "/api/status",
            get(
                |State(a): State<App>, Extension(Owner(s)): Extension<Owner>| async move {
                    Json(mail::snapshot(&a, &s).await)
                },
            ),
        )
        .route("/api/events", get(events))
        .route("/api/start", post(mail::start))
        .route("/api/answer", post(mail::answer))
        .route("/api/stop", post(mail::stop))
        .route("/api/reveal", post(mail::reveal))
        .route("/api/rotate", post(mail::rotate))
        .route("/api/settings", post(mail::settings))
        .route("/api/export", post(backup::start))
        .route("/api/download", get(backup::download))
        .route("/api/certificate", get(certificate))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth::protect));
    Router::new().merge(api)
        .route("/healthz",get(||async{"ok"}))
        .route("/",get(asset)).route("/favicon.png",get(asset)).route("/assets/:name",get(asset))
        .layer(DefaultBodyLimit::max(8192))
        .layer(middleware::map_response(|mut r:Response|async{
            // Never reflect parser errors or user-supplied values.
            if r.status().is_client_error() || r.status().is_server_error(){r=r.status().into_response();}
            let h=r.headers_mut();
            h.insert("cache-control",HeaderValue::from_static("no-store"));
            h.insert("referrer-policy",HeaderValue::from_static("no-referrer"));
            h.insert("x-content-type-options",HeaderValue::from_static("nosniff"));
            h.insert("x-frame-options",HeaderValue::from_static("DENY"));
            h.insert("cross-origin-resource-policy",HeaderValue::from_static("same-origin"));
            h.insert("content-security-policy",HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'none'; frame-ancestors 'none'; base-uri 'none'"));
            r
        })).with_state(app)
}

fn port(name: &str, default: u16) -> anyhow::Result<u16> {
    let n = env::var(name).map_or(Ok(default), |s| s.parse())?;
    anyhow::ensure!(n != 0, "Invalid port");
    Ok(n)
}

pub fn run() -> anyhow::Result<()> {
    tutabridge_core::util::harden_process();
    // Handle panic diagnostics without printing SDK errors or request bodies.
    std::panic::set_hook(Box::new(|_| eprintln!("TutaBridge worker failed.")));
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()?;
    let result = runtime.block_on(serve());
    runtime.shutdown_timeout(Duration::from_secs(3));
    result
}

async fn serve() -> anyhow::Result<()> {
    let root = PathBuf::from(env::var("TUTABRIDGE_DATA_DIR")?);
    let host = env::var("TB_HOST")?.to_ascii_lowercase();
    anyhow::ensure!(valid_host(&host), "Set TB_HOST to the certificate host");
    let web = port("TB_WEB_PORT", 8985)?;
    let imap = port("TB_IMAP_PORT", 19993)?;
    let smtp = port("TB_SMTP_PORT", 19465)?;
    anyhow::ensure!(
        web != imap && web != smtp && imap != smtp,
        "Published ports must differ"
    );
    let proxy = env::var("TB_UMBREL_HTTPS").is_ok_and(|s| s == "1");
    let origin = if web == 443 {
        format!("https://{host}")
    } else {
        format!("https://{host}:{web}")
    };
    let admin = if proxy {
        env::var("TB_ADMIN")?
    } else {
        fs::read_to_string(root.join("admin-password"))?
            .trim()
            .to_owned()
    };
    anyhow::ensure!(admin.len() >= 12, "Missing or short admin credential");
    backup::clear(&root)?;
    let service = Arc::new(Service {
        root,
        host,
        imap,
        smtp,
        proxy,
        origin,
        admin: Zeroizing::new(admin),
        auth: Default::default(),
        mail: Default::default(),
        events: broadcast::channel(128).0,
        #[cfg(test)]
        fixture: true,
    });
    let tls = tutabridge_core::tls::load_or_create_tls_acceptor()
        .map_err(|_| anyhow::anyhow!("Check the TLS key pair"))?;
    let bind = env::var("TB_LISTEN").unwrap_or_else(|_| "0.0.0.0:8443".into());
    let listener = TcpListener::bind(&bind).await?;
    let router = routes(service.clone());
    if mail::read().is_ok_and(|c| !c.email.is_empty()) {
        let _ = mail::begin(service.clone(), String::new(), Default::default()).await;
    }
    tokio::spawn(mail::supervise(service.clone()));
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut clients = tokio::task::JoinSet::new();
    eprintln!("TutaBridge web service ready");
    loop {
        tokio::select! {
            _=term.recv()=>break,
            _=tokio::signal::ctrl_c()=>break,
            Some(_)=clients.join_next()=>{},
            connection=listener.accept(), if clients.len()<128=>{
                let Ok((socket,_))=connection else{tokio::time::sleep(Duration::from_millis(100)).await; continue};
                let app=router.clone();
                let tls=tls.clone();
                clients.spawn(async move{
                    let http=hyper::server::conn::http1::Builder::new();
                    let mut http=http;
                    http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10)).max_buf_size(32768);
                    let handler=TowerToHyperService::new(app);
                    if proxy{
                        let _=http.serve_connection(TokioIo::new(socket),handler).await;
                    }else if let Ok(Ok(stream))=tokio::time::timeout(Duration::from_secs(8),tls.accept(socket)).await {
                        let _=http.serve_connection(TokioIo::new(stream),handler).await;
                    }
                });
            }
        }
    }
    clients.shutdown().await;
    let mut m = service.mail.lock().await;
    if let Some(h) = m.handle.as_mut() {
        h.stop().await;
    }
    drop(m);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hosts() {
        for name in ["x@a.b", "..", "_", "a.com:80", "host/path", "*.com", "x\n"] {
            assert!(!valid_host(name));
        }
        assert!(valid_host("umbrel-2.local"));
    }
    #[test]
    #[ignore = "Run through tests/web.py only"]
    fn fixture_server() {
        assert_eq!(env::var("TB_FIXTURE").as_deref(), Ok("synthetic"));
        assert!(env::var("TB_LISTEN").unwrap().starts_with("127.0.0.1:"));
        run().unwrap();
    }
}
