//! No endpoint keys, audit events or session database.
use std::time::Duration;
use wd_protocol::{BlindEnvelope, RouteToken, MAX_CONTROL_BYTES, MIN_ENVELOPE_BYTES};
#[derive(Debug, PartialEq)]
pub enum Reject {
    Expired,
    TooLarge,
    RateLimited,
    Unreachable,
}
pub trait BlindRelay {
    fn register(&mut self, ttl: Duration) -> Result<RouteToken, Reject>;
    fn forward(&mut self, envelope: BlindEnvelope) -> Result<(), Reject>;
    fn wake_agent(&mut self, sealed_request: BlindEnvelope) -> Result<(), Reject>;
    fn purge_expired(&mut self);
}
#[derive(serde::Serialize)]
pub struct IceLease {
    pub stun_uri: String,
    pub turn_uri: String,
    pub username: String,
    pub credential: String,
    pub ttl: Duration,
}
pub trait IceProvider {
    fn lease(&self, route: RouteToken) -> Result<IceLease, Reject>;
}
#[cfg(feature = "sqlite")]
pub type SqliteConfigPool = sqlx::SqlitePool;
#[cfg(feature = "postgres")]
pub type PostgresConfigPool = sqlx::PgPool;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime},
};
fn token() -> RouteToken {
    let mut b = [0; 32];
    OsRng.fill_bytes(&mut b);
    RouteToken(b)
}
struct Inbox {
    read: RouteToken,
    until: Instant,
    queue: VecDeque<Vec<u8>>,
    window: Instant,
    sent: u16,
}
pub struct Relay {
    routes: HashMap<RouteToken, Inbox>,
    bytes: usize,
    limit: usize,
    ttl: Duration,
    created: Instant,
    count: u16,
}
impl Relay {
    pub fn new(ttl: Duration, limit: usize) -> Self {
        Self {
            routes: HashMap::new(),
            limit: limit.clamp(MIN_ENVELOPE_BYTES, MAX_CONTROL_BYTES),
            ttl: ttl.clamp(Duration::from_secs(1), Duration::from_secs(600)),
            bytes: 0,
            created: Instant::now(),
            count: 0,
        }
    }
    pub fn read_token(&self, route: RouteToken) -> Option<RouteToken> {
        self.routes.get(&route).map(|i| i.read)
    }
    pub fn receive(
        &mut self,
        route: RouteToken,
        read: RouteToken,
    ) -> Result<Option<Vec<u8>>, Reject> {
        let i = self.routes.get_mut(&route).ok_or(Reject::Unreachable)?;
        if i.read != read || i.until <= Instant::now() {
            return Err(Reject::Unreachable);
        }
        let data = i.queue.pop_front();
        self.bytes -= data.as_ref().map_or(0, Vec::len);
        Ok(data)
    }
}
impl BlindRelay for Relay {
    fn register(&mut self, ttl: Duration) -> Result<RouteToken, Reject> {
        self.purge_expired();
        let now = Instant::now();
        if self.created.elapsed() >= Duration::from_secs(1) {
            self.created = now;
            self.count = 0
        }
        if ttl.is_zero() {
            return Err(Reject::Expired);
        }
        if self.routes.len() >= 4096 || self.count >= 64 {
            return Err(Reject::RateLimited);
        }
        self.count += 1;
        let id = token();
        self.routes.insert(
            id,
            Inbox {
                read: token(),
                until: now + ttl.min(self.ttl),
                queue: VecDeque::new(),
                window: now,
                sent: 0,
            },
        );
        Ok(id)
    }
    fn forward(&mut self, e: BlindEnvelope) -> Result<(), Reject> {
        let n = e.ciphertext.len();
        if !(MIN_ENVELOPE_BYTES..=self.limit).contains(&n) {
            return Err(Reject::TooLarge);
        }
        let i = self
            .routes
            .get_mut(&e.destination)
            .ok_or(Reject::Unreachable)?;
        let now = Instant::now();
        if now >= i.until {
            return Err(Reject::Expired);
        }
        if i.window.elapsed() >= Duration::from_secs(1) {
            i.window = now;
            i.sent = 0
        }
        if i.sent >= 64 || i.queue.len() >= 32 || self.bytes + n > 16 * 1024 * 1024 {
            return Err(Reject::RateLimited);
        }
        i.sent += 1;
        self.bytes += n;
        i.queue.push_back(e.ciphertext);
        Ok(())
    }
    fn wake_agent(&mut self, e: BlindEnvelope) -> Result<(), Reject> {
        self.forward(e)
    }
    fn purge_expired(&mut self) {
        let now = Instant::now();
        self.routes.retain(|_, i| {
            if i.until > now {
                return true;
            }
            self.bytes -= i.queue.iter().map(Vec::len).sum::<usize>();
            false
        });
    }
}
pub struct Turn {
    pub stun: String,
    pub turn: String,
    pub secret: Vec<u8>,
}
impl IceProvider for Turn {
    fn lease(&self, _: RouteToken) -> Result<IceLease, Reject> {
        if self.secret.len() < 32 {
            return Err(Reject::Unreachable);
        }
        let ttl = Duration::from_secs(300);
        let expiry = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Reject::Expired)?
            + ttl;
        let username = format!("{}:{}", expiry.as_secs(), hex::encode(token().0));
        let mut h =
            Hmac::<sha1::Sha1>::new_from_slice(&self.secret).map_err(|_| Reject::Unreachable)?;
        h.update(username.as_bytes());
        Ok(IceLease {
            username,
            credential: STANDARD.encode(h.finalize().into_bytes()),
            ttl,
            stun_uri: self.stun.clone(),
            turn_uri: self.turn.clone(),
        })
    }
}
type Shared = Arc<Mutex<Relay>>;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const OFF: StatusCode = StatusCode::SERVICE_UNAVAILABLE;
fn header(h: &HeaderMap, key: &str) -> Result<RouteToken, StatusCode> {
    let mut t = [0; 32];
    hex::decode_to_slice(h.get(key).ok_or(BAD)?.as_bytes(), &mut t).map_err(|_| BAD)?;
    Ok(RouteToken(t))
}
fn status(e: Reject) -> StatusCode {
    match e {
        Reject::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        Reject::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::NOT_FOUND,
    }
}
async fn register(State(r): State<Shared>) -> Result<Vec<u8>, StatusCode> {
    let mut g = r.lock().map_err(|_| OFF)?;
    let ttl = g.ttl;
    let id = g.register(ttl).map_err(status)?;
    Ok([id.0, g.read_token(id).ok_or(OFF)?.0].concat())
}
async fn deliver(
    State(r): State<Shared>,
    headers: HeaderMap,
    data: Bytes,
) -> Result<StatusCode, StatusCode> {
    let destination = header(&headers, "wd-route")?;
    r.lock()
        .map_err(|_| OFF)?
        .forward(BlindEnvelope {
            destination,
            ciphertext: data.to_vec(),
        })
        .map_err(status)?;
    Ok(StatusCode::ACCEPTED)
}
async fn receive(State(r): State<Shared>, headers: HeaderMap) -> Result<Vec<u8>, StatusCode> {
    let id = header(&headers, "wd-route")?;
    let read = header(&headers, "wd-read")?;
    Ok(r.lock()
        .map_err(|_| OFF)?
        .receive(id, read)
        .map_err(status)?
        .unwrap_or_default())
}
async fn ice(State(r): State<Shared>, headers: HeaderMap) -> Result<Json<IceLease>, StatusCode> {
    let id = header(&headers, "wd-route")?;
    let read = header(&headers, "wd-read")?;
    let mut g = r.lock().map_err(|_| OFF)?;
    g.purge_expired();
    if g.read_token(id) != Some(read) {
        return Err(StatusCode::NOT_FOUND);
    }
    let provider = Turn {
        stun: std::env::var("WD_STUN_URI").map_err(|_| OFF)?,
        turn: std::env::var("WD_TURN_URI").map_err(|_| OFF)?,
        secret: std::env::var("WD_TURN_SECRET")
            .map_err(|_| OFF)?
            .into_bytes(),
    };
    provider.lease(id).map(Json).map_err(status)
}
pub fn router() -> Router {
    let ttl = std::env::var("WD_ROUTE_TTL_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let limit = std::env::var("WD_MAX_ENVELOPE_BYTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(MAX_CONTROL_BYTES);
    let relay = Relay::new(Duration::from_secs(ttl), limit);
    let limit = relay.limit;
    let state = Arc::new(Mutex::new(relay));
    let weak = Arc::downgrade(&state);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(r) = weak.upgrade() else { break };
            if let Ok(mut g) = r.lock() {
                g.purge_expired()
            };
        }
    });
    Router::new()
        .route("/v1/register", post(register))
        .route("/v1/send", post(deliver))
        .route("/v1/receive", post(receive))
        .route("/v1/ice", post(ice))
        .layer(DefaultBodyLimit::max(limit))
        .layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                response
            },
        ))
        .with_state(state)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_reader_expiry_and_backpressure() {
        let mut r = Relay::new(Duration::from_secs(30), 100);
        let id = r.register(Duration::from_secs(1)).unwrap();
        let key = r.read_token(id).unwrap();
        let e = BlindEnvelope {
            destination: id,
            ciphertext: vec![4; 50],
        };
        for _ in 0..32 {
            r.forward(e.clone()).unwrap()
        }
        assert_eq!(r.forward(e.clone()), Err(Reject::RateLimited));
        assert!(r.receive(id, id).is_err());
        assert_eq!(r.receive(id, key).unwrap(), Some(e.ciphertext.clone()));
        r.routes.get_mut(&id).unwrap().until = Instant::now();
        assert_eq!(r.forward(e), Err(Reject::Expired));
        r.purge_expired();
        assert_eq!(r.bytes, 0);
        assert!(r.routes.is_empty());
        assert_eq!(r.read_token(id), None);
        assert_eq!(r.receive(id, key), Err(Reject::Unreachable));
    }
    #[tokio::test]
    async fn http_roundtrip() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;
        let app = router();
        let res = app
            .clone()
            .oneshot(Request::post("/v1/register").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.headers()["cache-control"], "no-store");
        let b = to_bytes(res.into_body(), 64).await.unwrap();
        let req = |path: &str| Request::post(path).header("wd-route", hex::encode(&b[..32]));
        let p = vec![42u8; 46];
        let res = app
            .clone()
            .oneshot(req("/v1/send").body(Body::from(p.clone())).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::ACCEPTED);
        let res = app
            .oneshot(
                req("/v1/receive")
                    .header("wd-read", hex::encode(&b[32..]))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.headers()["cache-control"], "no-store");
        assert_eq!(to_bytes(res.into_body(), 64).await.unwrap(), p);
    }
}
