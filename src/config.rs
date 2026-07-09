use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    pub server: ServerConfig,
    pub token_server: TokenServerConfig,
    pub clients: HashMap<String, ClientConfig>,
    pub logging: LoggingConfig,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ServerConfig {
    pub port: u16,
    pub host: String,
    pub require_auth: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TokenServerConfig {
    pub url: String,
    pub method: String,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ClientConfig {
    pub username: String,
    pub password: String,
    pub relay_to: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct LoggingConfig {
    pub level: String,
}

impl Config {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, anyhow::Error> {
        let settings = config::Config::builder()
            .add_source(config::File::from(path.as_ref()))
            .add_source(config::Environment::with_prefix("GM_RELAY"))
            .build()?;

        settings.try_deserialize::<Self>().map_err(|e| anyhow::anyhow!(e))
    }
}