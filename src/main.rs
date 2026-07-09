use anyhow::Result;
use chrono::Local;
use config::Config;
use log::{trace, debug, info, warn, error};

mod config;
mod error;
mod server;
mod forward;
mod auth;

#[tokio::main]
async fn main() -> Result<()> {
    // Load config first to get logging level
    let config = match Config::load("config.toml") {
        Ok(cfg) => cfg,
        Err(e) => {
            // Use stderr since logger isn't initialized yet
            eprintln!("Failed to load configuration: {:?}", e);
            return Err(e);
        }
    };

    // Initialize logger with level from config
    let log_level = config.logging.level.parse().unwrap_or(log::LevelFilter::Info);
    let log_file = format!("gm-relay-{}.log", Local::now().format("%m%d"));
    
    // Open log file in append mode, create if not exists
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .unwrap_or_else(|e| {
            eprintln!("Failed to open log file {}: {:?}", log_file, e);
            std::process::exit(1);
        });
    
    env_logger::Builder::new()
        .filter_level(log_level)
        .format(|buf, record| {
            use std::io::Write;
            writeln!(
                buf,
                "{} [{}] [{}:{}] - {}",
                chrono::Local::now().format("%Y-%m-%dT%H:%M:%S"),
                record.level(),
                record.file().unwrap_or("unknown"),
                record.line().unwrap_or(0),
                record.args()
            )
        })
        .target(env_logger::Target::Pipe(Box::new(file)))
        .init();

    info!("Starting GM Relay server");
    info!("Loaded configuration successfully");
    info!("Log level set to: {:?}", log_level);
    info!("Appending logs to {}", log_file);
    
    // Log test messages to verify configuration
    trace!("[TEST] This is a test TRACE message");
    debug!("[TEST] This is a test DEBUG message");
    info!("[TEST] This is a test INFO message");
    warn!("[TEST] This is a test WARN message");
    error!("[TEST] This is a test ERROR message");

    // Start the SMTP server
    server::start(config).await?;

    Ok(())
}