#[tokio::main]
async fn main() -> std::io::Result<()> {
    let addr = std::env::var("WD_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, wd_signaling::router()).await
}
