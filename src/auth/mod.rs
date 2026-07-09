use crate::config::Config;
use crate::error::{AppError, Result};
use log::{debug, info};
use std::collections::HashMap;

mod token_client;
pub use token_client::TokenClient;

pub struct AuthManager {
    pub client_credentials: HashMap<String, ClientAuth>,
    token_client: TokenClient,
}

#[derive(Debug)]
pub struct ClientAuth {
    pub username: String,
    pub password_hash: String,
    pub relay_to: String,
}

impl AuthManager {
    pub fn new(config: &Config) -> Self {
        let mut client_credentials = HashMap::new();
        info!("Loading clients from config");

        for (client_name, client_config) in &config.clients {
            info!("Processing client: {}", client_name);
            // Hash the password using bcrypt with cost 12
            let password_hash = bcrypt::hash(&client_config.password, 12).unwrap_or_else(|e| {
                log::warn!(
                    "Failed to hash password for {}: {}, using plain text as fallback",
                    client_config.username,
                    e
                );
                client_config.password.clone()
            });

            let username = client_config.username.clone();
            debug!("Adding client: [name={}] username={} hash={}... ({} chars)",
                client_name,
                username,
                &password_hash[0..8],  // Show first 8 chars of hash
                password_hash.len()
            );
            client_credentials.insert(
                username.clone(),
                ClientAuth {
                    username,
                    password_hash,
                    relay_to: client_config.relay_to.clone(),
                },
            );
        }

        info!("Loaded {} clients", client_credentials.len());

        let token_client = TokenClient::new(config);

        Self {
            client_credentials,
            token_client,
        }
    }

    pub async fn authenticate_client(&self, username: &str, password: &str) -> Result<String> {
        info!("Authenticating client: '{}'", username);
        debug!("All client usernames: {:?}", self.client_credentials.keys());

        // Normalize username by trimming whitespace
        let normalized_username = username.trim();
        info!("Normalized username: '{}' (input length: {})", normalized_username, username.len());

        let client_auth = self
            .client_credentials
            .get(normalized_username)
            .ok_or_else(|| {
                let err_msg = format!("Client not found: '{}'", normalized_username);
                debug!("Client lookup failed: {}", err_msg);
                debug!("All client keys: {:?}", self.client_credentials.keys());
                AppError::AuthError(err_msg)
            })?;

        // First try bcrypt verification
        let bcrypt_result = bcrypt::verify(password, &client_auth.password_hash);
        info!("BCrypt verification result: {:?}", bcrypt_result);
        
        if let Ok(true) = bcrypt_result {
            info!("Auth successful via BCrypt for {}", username);
            return Ok(client_auth.relay_to.clone());
        }

        // Fallback to plaintext comparison
        let plaintext_match = password == client_auth.password_hash;
        info!(
            "Plaintext fallback check: {} (input len: {}, stored len: {})",
            plaintext_match,
            password.len(),
            client_auth.password_hash.len()
        );
        
        if plaintext_match {
            info!("Auth successful via plaintext for {}", username);
            Ok(client_auth.relay_to.clone())
        } else {
            Err(AppError::AuthError(format!(
                "Invalid password for {} (bcrypt: {:?}, plaintext: {})",
                username, bcrypt_result, plaintext_match
            )))
        }
    }

    pub async fn retrieve_access_token(&mut self, token_code: &str) -> Result<String> {
        self.token_client.retrieve_access_token(token_code).await
    }

    pub async fn authenticate_and_get_token(
        &mut self,
        username: &str,
        password: &str,
    ) -> Result<String> {
        let token_code = self.authenticate_client(username, password).await?;
        self.retrieve_access_token(&token_code).await
    }

    pub async fn get_access_token_for_username(&mut self, username: &str) -> Result<String> {
        let password = {
            let client_auth = self
                .client_credentials
                .get(username)
                .ok_or_else(|| AppError::AuthError(format!("Client not found: {}", username)))?;
            client_auth.password_hash.clone()
        };

        self.authenticate_and_get_token(username, &password).await
    }
}

impl AuthManager {
    /// For testing: checks if client exists
    pub fn has_client(&self, username: &str) -> bool {
        self.client_credentials.contains_key(username)
    }

    /// For testing: gets client's password hash
    pub fn get_client_password_hash(&self, username: &str) -> Option<&str> {
        self.client_credentials
            .get(username)
            .map(|c| c.password_hash.as_str())
    }
}
