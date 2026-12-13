use super::*;
use std::time::Instant;
use tokio::sync::oneshot;
use tutabridge_core::{
    bridge::{BridgeHandle, BridgeStatus},
    bridge_password,
    config::{self, Config},
    tuta::{PersistencePolicy, TwoFactorCallback},
};

pub const BUSY: Code = Code::CONFLICT;
type Reply = oneshot::Sender<u32>;
pub type Challenge = oneshot::Sender<Reply>;

pub fn email_valid(email: &str) -> bool {
    let Some((name, domain)) = email.split_once('@') else {
        return false;
    };
    email.len() <= 254
        && !name.is_empty()
        && !name.starts_with('.')
        && !name.starts_with('-')
        && !email.contains("..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
        && domain.contains('.')
        && valid_host(domain)
}
pub fn read() -> Result<Config, Code> {
    let c = config::load_config()
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)?
        .ok_or(Code::SERVICE_UNAVAILABLE)?;
    if c.api_url != Config::default().api_url
        || c.pass_path.as_deref() != Some("Tuta/Bridge")
        || c.authinfo_path.is_some()
        || c.mcp_permission.is_enabled()
        || c.imap_port != 1143
        || c.smtp_port != 1025
        || c.bind_addr.to_string() != "0.0.0.0"
        || (!c.email.is_empty() && !email_valid(&c.email))
    {
        return Err(Code::SERVICE_UNAVAILABLE);
    }
    Ok(c)
}

pub struct Attempt {
    id: String,
    owner: String,
    expires: u64,
    deadline: Instant,
    code: Option<Reply>,
    cancel: Option<oneshot::Sender<()>>,
}
#[derive(Default)]
pub struct Mail {
    pub handle: Option<BridgeHandle>,
    job: Option<Attempt>,
    stopping: bool,
    pub error: Option<&'static str>,
    pub reauth: bool,
    pub backup: backup::Export,
    limit: auth::Limit,
}

impl Mail {
    pub fn running(&self) -> bool {
        self.handle.is_some()
    }
    fn idle(&self) -> Result<(), Code> {
        if self.running() || self.job.is_some() || self.stopping || self.backup.busy {
            Err(BUSY)
        } else {
            Ok(())
        }
    }
    pub fn cancel_owner(&mut self, owner: &str) {
        if let Some(job) = self.job.as_mut().filter(|j| j.owner == owner) {
            if let Some(cancel) = job.cancel.take() {
                let _ = cancel.send(());
            }
        }
    }
}

pub async fn snapshot(app: &App, owner: &str) -> Value {
    let m = app.mail.lock().await;
    let c = read().ok();
    let email = c.as_ref().map(|c| c.email.as_str()).unwrap_or_default();
    let mut phase = if email.is_empty() {
        "setup"
    } else if m.reauth {
        "reauth"
    } else {
        "stopped"
    };
    let mut stats = json!({"ws_status":"Stopped","uptime_secs":null,"started_at_ms":null,"clients":[],"mails_synced":0});
    let mut attempt = Value::Null;
    if let Some(j) = &m.job {
        let own = j.owner == owner;
        phase = if j.code.is_some() && own {
            "totp"
        } else {
            "starting"
        };
        attempt = json!({"id":own.then_some(&j.id),"expires":j.expires,"owned":own});
    } else if let Some(h) = &m.handle {
        stats = json!(h.stats().await);
        phase = if stats["ws_status"] == "Connected" {
            "connected"
        } else {
            "interrupted"
        };
        #[cfg(test)]
        if app.fixture {
            phase = "connected";
            stats = super::fixture::stats();
        }
    } else if m.stopping {
        phase = "stopping";
    }
    let mut error = m.error;
    if c.is_none() {
        phase = "invalid";
        error=Some("Check the volume, ports and server configuration. Restore missing data before continuing.")
    }
    json!({"phase":phase,"stats":stats,"attempt":attempt,"error":error,"backup":m.backup.view(owner),
        "version":env!("CARGO_PKG_VERSION"),"host":app.host,"imap_port":app.imap,"smtp_port":app.smtp,
        "email":email,"sync_limit":c.as_ref().map(|v|v.sync_limit),"strict":c.as_ref().map(|v|v.strict_threading),
        "saved":!email.is_empty() && !m.reauth,"can_reveal":!email.is_empty() && c.as_ref().is_some_and(|c|c.bridge_password.is_some()),
        "test":cfg!(test)})
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    email: Option<String>,
    password: Option<Zeroizing<String>>,
}

pub async fn start(
    State(app): State<App>,
    Extension(Owner(sid)): Extension<Owner>,
    Json(input): Json<Start>,
) -> Result<(Code, Json<Value>), Code> {
    let job = begin(app, sid, input).await?;
    Ok((Code::ACCEPTED, Json(job)))
}

pub async fn begin(app: App, owner: String, input: Start) -> Result<Value, Code> {
    let mut m = app.mail.lock().await;
    m.idle()?;
    let original = read()?;
    let mut cfg = original.clone();
    if cfg.email.is_empty() {
        cfg.email = input.email.unwrap_or_default().trim().to_lowercase();
    } else if input.email.as_ref().is_some_and(|e| *e != cfg.email) {
        return Err(BUSY);
    }
    if !email_valid(&cfg.email)
        || ((original.email.is_empty() || m.reauth)
            && input.password.as_ref().is_none_or(|s| s.is_empty()))
    {
        return Err(Code::BAD_REQUEST);
    }
    m.limit.take(5)?;
    let id = random();
    let timeout = Duration::from_secs(if cfg!(test) { 6 } else { 180 });
    let expires = now() + timeout.as_secs();
    let (cancel, rx) = oneshot::channel();
    m.error = None;
    m.job = Some(Attempt {
        id: id.clone(),
        owner,
        expires,
        deadline: Instant::now() + timeout,
        code: None,
        cancel: Some(cancel),
    });
    drop(m);
    app.notify();
    tokio::spawn(async move {
        let mut h = BridgeHandle::new();
        let (send, mut asked) = oneshot::channel();
        let mut result = {
            let start = authenticate(&app, &mut h, &mut cfg, input.password, send);
            tokio::pin!(start);
            tokio::pin!(rx);
            let timer = tokio::time::sleep(timeout);
            tokio::pin!(timer);
            let mut listening = true;
            loop {
                tokio::select! {
                    biased;
                    _=&mut rx=>break Err("Sign-in cancelled."),
                    _=&mut timer=>break Err("Sign-in expired. Start again with a fresh code."),
                    response=&mut asked, if listening=>{
                        listening=false;
                        if let Ok(tx)=response {
                            if let Some(job)=app.mail.lock().await.job.as_mut(){job.code=Some(tx);}
                            app.notify();
                        }
                    }
                    res=&mut start=>break res
                }
            }
        };
        let mut m = app.mail.lock().await;
        if m.job.take().is_none_or(|j| j.cancel.is_none()) {
            result = Err("Sign-in cancelled.");
        }
        if result.is_ok()
            && original.email.is_empty()
            && config::save_first_account(&original, &cfg).is_err()
        {
            result = Err("Could not save the account. Check storage and file permissions.");
        }
        match result {
            Ok(()) => {
                follow(&app, &h);
                #[cfg(test)]
                if app.fixture {
                    super::fixture::activity(app.events.clone());
                }
                m.handle = Some(h);
                m.reauth = false;
                m.error = None;
            }
            Err(msg) => {
                h.stop().await;
                m.error = Some(msg);
                if msg == REAUTH {
                    m.reauth = true;
                }
            }
        }
        drop(m);
        app.notify();
    });
    Ok(json!({"id":id,"expires":expires}))
}

const REAUTH: &str = "The saved session is missing or no longer valid. Sign in to Tuta again.";
fn safe_error(error: &str) -> &'static str {
    let s = error.to_lowercase();
    if s.contains("saved session rejected")
        || s.contains("no saved session")
        || s.contains("invalid session")
    {
        REAUTH
    } else if s.contains("474")
        || s.contains("rejects this version")
        || s.contains("invalidsoftwareversion")
    {
        "Tuta requires a newer client. Update this image."
    } else if s.contains("429")
        || s.contains("too many")
        || s.contains("toomany")
        || s.contains("503")
        || s.contains("temporarily unavailable")
    {
        "Tuta is busy or limiting sign-ins. Wait before retrying."
    } else if s.contains("u2f") {
        "This account requires a security key. Only TOTP is supported."
    } else if s.contains("2fa") {
        "The code was rejected or expired. Sign in again with a fresh code."
    } else if s.contains("address") || s.contains("cannot listen") {
        "Cannot open the mail ports. Check for another instance."
    } else if s.contains("store")
        || s.contains("pass ")
        || s.contains("storage")
        || s.contains("tls setup")
    {
        "Check the certificate, GPG key and storage permissions."
    } else {
        "Tuta sign-in failed. Check your credentials and network connection."
    }
}

async fn authenticate(
    _app: &App,
    h: &mut BridgeHandle,
    cfg: &mut Config,
    password: Option<Zeroizing<String>>,
    send: Challenge,
) -> Result<(), &'static str> {
    let (candidate, pw) = bridge_password::prepare_first_login(cfg.clone())
        .await
        .map_err(|_| "Cannot prepare the local password.")?;
    *cfg = candidate;
    #[cfg(test)]
    if _app.fixture {
        return super::fixture::sign_in(password, send).await;
    }
    h.start_with_policy(
        cfg.clone(),
        password.map(|mut p| std::mem::take(&mut *p)),
        Some(pw),
        Some(TwoFactorCallback::Web(send)),
        PersistencePolicy::PreserveExistingRequired,
    )
    .await
    .map_err(|e| safe_error(&e))
}

fn follow(app: &App, h: &BridgeHandle) {
    let mut events = h.subscribe_activity();
    let mut dirty = h.subscribe_stats();
    let out = app.events.clone();
    tokio::spawn(async move {
        loop {
            let item = tokio::select! {
                e=events.recv()=> match e {
                    Ok(e)=>Some(json!(e)),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>None,
                    Err(_)=>return
                },
                d=dirty.recv()=>if matches!(d,Err(tokio::sync::broadcast::error::RecvError::Closed)){return}else{None}
            };
            let _ = out.send(item);
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    id: String,
    code: Option<Zeroizing<String>>,
}
pub async fn answer(
    State(app): State<App>,
    Extension(Owner(sid)): Extension<Owner>,
    Json(body): Json<Answer>,
) -> Result<Code, Code> {
    let mut m = app.mail.lock().await;
    let j = m
        .job
        .as_mut()
        .filter(|j| {
            j.owner == sid && j.id == body.id && j.deadline > Instant::now() && j.cancel.is_some()
        })
        .ok_or(BUSY)?;
    if let Some(code) = body.code {
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Code::BAD_REQUEST);
        }
        j.code
            .take()
            .ok_or(BUSY)?
            .send(code.parse().map_err(|_| Code::BAD_REQUEST)?)
            .map_err(|_| BUSY)?;
    } else {
        m.cancel_owner(&sid);
    }
    app.notify();
    Ok(Code::ACCEPTED)
}

pub async fn stop(State(app): State<App>) -> Result<Code, Code> {
    let mut m = app.mail.lock().await;
    if m.backup.busy {
        return Err(BUSY);
    }
    let mut handle = m.handle.take().ok_or(BUSY)?;
    m.stopping = true;
    drop(m);
    app.notify();
    tokio::spawn(async move {
        handle.stop().await;
        app.mail.lock().await.stopping = false;
        app.notify();
    });
    Ok(Code::ACCEPTED)
}

pub async fn supervise(app: App) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let mut m = app.mail.lock().await;
        if let Some(h) = m.handle.as_ref() {
            if let BridgeStatus::Error(reason) = h.status().await {
                m.handle.take().unwrap().stop().await;
                m.reauth = safe_error(&reason) == REAUTH;
                m.error = Some(if m.reauth {
                    REAUTH
                } else {
                    "The mail service stopped unexpectedly. Check the ports and reconnect."
                });
                app.notify();
            }
        }
        if let Some(j) = &m.job {
            if !j.owner.is_empty() && !app.auth.lock().await.valid(&j.owner) {
                let id = j.owner.clone();
                m.cancel_owner(&id);
            }
        }
        if m.backup.expire(&app.root) {
            app.notify();
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    sync_limit: usize,
    strict: bool,
}
pub async fn settings(State(app): State<App>, Json(data): Json<Settings>) -> Result<Code, Code> {
    if data.sync_limit > 100_000 {
        return Err(Code::BAD_REQUEST);
    }
    let m = app.mail.lock().await;
    m.idle()?;
    let mut cfg = read()?;
    cfg.sync_limit = data.sync_limit;
    cfg.strict_threading = data.strict;
    config::save_config(&cfg).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    app.notify();
    Ok(Code::NO_CONTENT)
}

pub async fn reveal(State(app): State<App>) -> Result<Json<Value>, Code> {
    let _m = app.mail.lock().await;
    let c = read()?;
    if c.email.is_empty() {
        return Err(BUSY);
    }
    Ok(Json(json!({"password":c.bridge_password.ok_or(BUSY)?})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotate {
    confirm: bool,
}
pub async fn rotate(State(app): State<App>, Json(data): Json<Rotate>) -> Result<Code, Code> {
    let m = app.mail.lock().await;
    m.idle()?;
    let mut c = read()?;
    if c.email.is_empty() || !data.confirm {
        return Err(Code::BAD_REQUEST);
    }
    bridge_password::regenerate(&mut c).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    app.notify();
    Ok(Code::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_accounts() {
        for bad in [
            "-a@test.com",
            "a/../x@a.b",
            ".@x.org",
            "x@y.z/",
            "a@b.c@d",
            "x\n@tuta.com",
            "hello",
        ] {
            assert!(!email_valid(bad));
        }
        assert!(email_valid("person+alias@tuta.com"));
    }
    #[test]
    fn no_raw_errors() {
        assert_eq!(safe_error("Login failed: Saved session rejected"), REAUTH);
        for s in ["2FA failed", "474", "503", "429", "internal"] {
            assert!(!safe_error(&format!("{s} PRIVATE")).contains("PRIVATE"));
        }
    }
}
