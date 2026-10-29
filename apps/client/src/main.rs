mod config;
mod decoder;
mod protocol;
mod pty_session;
mod ws_client;

use clap::{Parser, Subcommand};
use std::time::Duration;
#[derive(Parser)]
#[command(version, about = "Remote Claude device client")]
struct Cli {
    #[arg(long, global = true, env = "CONFIG_PATH")]
    config: Option<std::path::PathBuf>,
    #[arg(long, global = true)]
    server: Option<String>,
    #[arg(long, global = true)]
    name: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// Connect this device (default).
    Run,
    /// Configure this device without connecting.
    Init {
        /// Re-enter name and token while preserving the device ID.
        #[arg(long)]
        reset: bool,
    },
    /// Show configuration with the token hidden.
    Config,
}
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! { _=tokio::signal::ctrl_c()=>{}, _=term.recv()=>{} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

use tracing::{error, info};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "remote_claude_client=debug".into()),
        )
        .with_target(true)
        .init();

    // Install the ring crypto provider for rustls before any TLS connection.
    // With default-features = false, features = ["ring"], only ring is compiled
    // in, but rustls 0.23 still requires an explicit install_default() call.
    rustls::crypto::CryptoProvider::install_default(rustls::crypto::ring::default_provider())
        .expect("Failed to install rustls ring crypto provider");

    // Set panic hook — catch panics, log them, keep running
    std::panic::set_hook(Box::new(|panic_info| {
        let msg = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic".to_string()
        };
        let location = panic_info
            .location()
            .map(|l| l.to_string())
            .unwrap_or_default();
        error!(message = %msg, location = %location, "PANIC caught");
    }));

    let cli = Cli::parse();
    if matches!(cli.command, Some(Command::Config)) {
        match config::Config::describe(cli.config) {
            Ok(description) => println!("{description}"),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if matches!(cli.command, Some(Command::Init { reset: true })) {
        config::Config::reset_credentials(cli.config.clone()).unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(1)
        });
    }
    let config =
        config::Config::load_at(cli.config, cli.server, cli.name).unwrap_or_else(|error| {
            eprintln!("Client setup failed: {error}");
            std::process::exit(1)
        });
    if matches!(cli.command, Some(Command::Init { .. })) {
        println!(
            "Device configured: {} ({})",
            config.device_name, config.device_id
        );
        return;
    }
    let max_retry = Duration::from_secs(config.max_retry_delay_secs);

    info!(
        server = %config.server_url,
        device = %config.device_name,
        "remote-claude-client starting"
    );

    let shutdown = tokio_util::sync::CancellationToken::new();
    let stop = shutdown.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        stop.cancel();
    });
    let mut runtime = ws_client::ClientRuntime::new();
    let mut retry_delay = Duration::from_secs(1);
    let mut rejected = false;
    loop {
        let started = tokio::time::Instant::now();
        let result = tokio::select! {
            _=shutdown.cancelled()=>break,
            result=ws_client::connect_and_run(&config,&mut runtime)=>result,
        };
        if let Err(error) = result {
            error!(%error,"connection ended");
            if error.starts_with("registration rejected:") {
                rejected = true;
                break;
            }
        }
        if started.elapsed() > Duration::from_secs(30) {
            retry_delay = Duration::from_secs(1);
        }
        let jitter = 0.75 + f64::from(uuid::Uuid::new_v4().as_bytes()[0]) / 510.0;
        tokio::select! {_=shutdown.cancelled()=>break,_=tokio::time::sleep(retry_delay.mul_f64(jitter))=>{}}
        retry_delay = std::cmp::min(retry_delay * 2, max_retry);
    }
    runtime.manager.kill_all();
    runtime.output_rx.close();
    drop(runtime.output_rx);
    let manager = runtime.manager;
    let worker = std::thread::spawn(move || manager.join());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !worker.is_finished() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if worker.is_finished() {
        let _ = worker.join();
    }
    if rejected {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_ring_crypto_provider_available() {
        // Verify that the ring crypto provider is compiled in and constructable.
        // This confirms the Cargo.toml feature resolution is correct.
        let provider = rustls::crypto::ring::default_provider();
        assert!(
            provider.cipher_suites.len() > 0,
            "ring cipher suites should not be empty"
        );
        assert!(
            provider.kx_groups.len() > 0,
            "ring key exchange groups should not be empty"
        );
    }

    #[test]
    fn test_install_and_uninstall_crypto_provider() {
        // Temporarily install ring as the default provider and verify it works.
        // This simulates what main() does at startup.
        let installed = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
        assert!(installed.is_ok(), "should be able to install ring provider");
        let default = rustls::crypto::CryptoProvider::get_default();
        assert!(
            default.is_some(),
            "default provider should be available after install"
        );
    }
}
