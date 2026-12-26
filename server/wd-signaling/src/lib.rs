//! No endpoint keys, audit events or session database.
use std::time::Duration;
use wd_protocol::{BlindEnvelope, RouteToken};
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
#[cfg(feature = "service")]
pub fn router() -> axum::Router {
    todo!("Mount authenticated routes after quotas and TTL enforcement")
}
#[cfg(feature = "sqlite")]
pub type SqliteConfigPool = sqlx::SqlitePool;
#[cfg(feature = "postgres")]
pub type PostgresConfigPool = sqlx::PgPool;
