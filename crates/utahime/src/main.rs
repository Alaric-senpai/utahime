//! Utahime, a fast local music player.

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                // Tag readers warn about harmless oddities in some files; keep those quiet
                // unless the user asks for them with RUST_LOG.
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,lofty=error")),
        )
        .init();
    utahime_app::run()
}
