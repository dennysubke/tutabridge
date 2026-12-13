use super::*;
use axum::{
    extract::Request,
    http::{HeaderMap, Method},
    middleware::Next,
};
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};
use tutabridge_core::util::secret_eq;

const COOKIE: &str = "__Host-tutabridge";
const ABSOLUTE: Duration = Duration::from_secs(8 * 3600);
const IDLE: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Limit(VecDeque<Instant>);
impl Limit {
    pub fn take(&mut self, max: usize) -> Result<(), Code> {
        self.0.retain(|t| t.elapsed() < Duration::from_secs(60));
        if self.0.len() >= max {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        self.0.push_back(Instant::now());
        Ok(())
    }
}

struct Session {
    born: Instant,
    last: Instant,
    csrf: String,
}

#[derive(Default)]
pub struct Auth {
    sessions: HashMap<String, Session>,
    attempts: Limit,
}
impl Auth {
    pub fn valid(&mut self, sid: &str) -> bool {
        self.sessions
            .retain(|_, s| s.born.elapsed() < ABSOLUTE && s.last.elapsed() < IDLE);
        self.sessions.contains_key(sid)
    }
}

#[derive(Clone)]
pub struct Owner(pub String);

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name)?.to_str().ok()
}

fn session_key(h: &HeaderMap) -> String {
    header(h, "cookie")
        .unwrap_or_default()
        .split(';')
        .filter_map(|s| s.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_owned())
        .unwrap_or_default()
}

pub async fn protect(
    State(app): State<App>,
    mut req: Request,
    next: Next,
) -> Result<Response, Code> {
    let h = req.headers();
    let writing = req.method() == Method::POST;
    if req.uri().query().is_some()
        || header(h, "sec-fetch-site").is_some_and(|s| s != "same-origin" && s != "none")
        || (writing || h.contains_key("origin")) && header(h, "origin") != Some(app.origin.as_str())
        || (!app.proxy && header(h, "host") != app.origin.strip_prefix("https://"))
        || (writing && header(h, "content-type") != Some("application/json"))
    {
        return Err(Code::FORBIDDEN);
    }
    if req.uri().path() != "/api/login" {
        let sid = session_key(h);
        let mut a = app.auth.lock().await;
        if !a.valid(&sid) {
            return Err(Code::UNAUTHORIZED);
        }
        let s = a.sessions.get_mut(&sid).unwrap();
        if writing {
            if !secret_eq(header(h, "x-csrf-token").unwrap_or_default(), &s.csrf) {
                return Err(Code::FORBIDDEN);
            }
            s.last = Instant::now();
        }
        req.extensions_mut().insert(Owner(sid));
    }
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    password: Zeroizing<String>,
}

pub async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<Login>,
) -> Result<Response, Code> {
    let mut a = app.auth.lock().await;
    a.attempts.take(8)?;
    if !secret_eq(&body.password, &app.admin) {
        return Err(Code::UNAUTHORIZED);
    }
    let previous = session_key(&headers);
    a.valid(&previous);
    a.sessions.remove(&previous);
    if a.sessions.len() >= 8 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    let sid = random();
    let cookie = format!(
        "{COOKIE}={sid}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={}",
        ABSOLUTE.as_secs()
    );
    a.sessions.insert(
        sid,
        Session {
            born: Instant::now(),
            last: Instant::now(),
            csrf: random(),
        },
    );
    Ok(([("set-cookie", cookie)], Code::NO_CONTENT).into_response())
}

pub async fn session(
    State(app): State<App>,
    Extension(Owner(sid)): Extension<Owner>,
) -> Result<Json<Value>, Code> {
    let a = app.auth.lock().await;
    Ok(Json(
        json!({"csrf":a.sessions.get(&sid).ok_or(Code::UNAUTHORIZED)?.csrf}),
    ))
}

pub async fn logout(State(app): State<App>, Extension(Owner(sid)): Extension<Owner>) -> Response {
    app.auth.lock().await.sessions.remove(&sid);
    app.mail.lock().await.cancel_owner(&sid);
    (
        [(
            "set-cookie",
            format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"),
        )],
        Code::NO_CONTENT,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_and_absolute_expiry() {
        let mut auth = Auth::default();
        for (age, idle) in [(ABSOLUTE, Duration::ZERO), (IDLE, IDLE)] {
            auth.sessions.insert(
                "id".into(),
                Session {
                    born: Instant::now() - age,
                    last: Instant::now() - idle,
                    csrf: random(),
                },
            );
            assert!(!auth.valid("id"));
        }
    }
    #[test]
    fn limit_resets() {
        let mut limit = Limit::default();
        assert!(limit.take(1).is_ok());
        assert_eq!(limit.take(1), Err(Code::TOO_MANY_REQUESTS));
        limit.0[0] -= Duration::from_secs(61);
        assert!(limit.take(1).is_ok());
    }
}
