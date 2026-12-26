use std::{
    fs,
    io::{self, IsTerminal},
    net::Ipv4Addr,
    process::ExitCode,
};

use anyhow::Context;
use patina::{
    config::Config,
    db,
    web::{self, AppState},
};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Patina stopped: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    tracing_subscriber::fmt()
        .with_max_level(config.log_level)
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .init();

    // Before the database, so a second copy of the app stops here instead of
    // migrating a database that the first one is using.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
        .await
        .with_context(|| format!("could not listen on port {}", config.port))?;

    let path = &config.database;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    }
    let pool = db::connect(path)
        .await
        .with_context(|| format!("database {}", path.display()))?;

    tracing::info!("database ready at {}", path.display());
    tracing::info!("listening on http://{}", listener.local_addr()?);

    let app = web::router(AppState { pool: pool.clone() });
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    pool.close().await;
    Ok(())
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c()
        .await
        .expect("could not listen for Ctrl+C");
    tracing::info!("shutting down");
}
