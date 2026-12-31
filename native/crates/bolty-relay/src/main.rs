use anyhow::Result;
use bolty_relay::Relay;
use bolty_relay::config::Config;
use bolty_relay::webpush::Vapid;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("generate-vapid-key") {
        let (private_key, public_key) = Vapid::generate();
        println!("BOLTY_RELAY_VAPID_PRIVATE_KEY={private_key}\n# public key: {public_key}");
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let config = Config::from_env()?;
    let listener = tokio::net::TcpListener::bind(config.addr).await?;
    tracing::info!(addr = %listener.local_addr()?, "bolty-relay listening");
    Relay::new(config)?.serve(listener).await
}
