use crate::config::Config;
use crate::error::{AppError, Result};
use chrono::{DateTime, FixedOffset, Utc};
use log::{info, trace};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
struct TokenRequest {
    uuid: String,
    key: String,
    getToken: GetToken,
}

#[derive(Debug, Serialize)]
struct GetToken {
    code: String,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    getToken: TokenResponseData,
}

#[derive(Debug, Deserialize)]
struct TokenResponseData {
    data: TokenData,
}

#[derive(Debug, Deserialize)]
struct TokenData {
    token: String,
    expiry: String,
}

#[derive(Debug)]
pub struct TokenCache {
    access_token: String,
    expires_at: Option<Instant>,
}

pub struct TokenClient {
    client: Client,
    config: crate::config::TokenServerConfig,
    cache: Option<TokenCache>,
}

impl TokenClient {
    pub fn new(config: &Config) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("Failed to create HTTP client");

        Self {
            client,
            config: config.token_server.clone(),
            cache: None,
        }
    }

    pub async fn retrieve_access_token(&mut self, token_code: &str) -> Result<String> {
        trace!("[TOKEN] Checking token cache");
        // Check if we have a valid cached token
        if let Some(cache) = &self.cache {
            if let Some(expires_at) = cache.expires_at {
                if Instant::now() < expires_at {
                    trace!("[TOKEN] Using cached access token");
                    return Ok(cache.access_token.clone());
                } else {
                    trace!("[TOKEN] Cached token expired");
                }
            } else {
                // Token without expiration, use it
                trace!("[TOKEN] Using cached access token (no expiration)");
                return Ok(cache.access_token.clone());
            }
        }

        // Retrieve new token
        trace!("[TOKEN] Retrieving new access token for code: {}", token_code);
        let token_response = self.make_token_request(token_code).await?;
        trace!("[TOKEN] Received token response");

        // Parse expiry time
        let expires_at = parse_expiry(&token_response.getToken.data.expiry)
            .map(|exp| Instant::now() + exp);

        trace!("[TOKEN] Token expires at: {:?}", expires_at);
        trace!("[TOKEN] Caching new access token with expiration: {:?}", expires_at);
        
        self.cache = Some(TokenCache {
            access_token: token_response.getToken.data.token.clone(),
            expires_at,
        });

        trace!("[TOKEN] Returning new access token");
        Ok(token_response.getToken.data.token)
    }

    async fn make_token_request(&self, token_code: &str) -> Result<TokenResponse> {
        trace!("[TOKEN] Creating token request for code: {}", token_code);
        let request_body = TokenRequest {
            uuid: self.config.client_id.clone(),
            key: self.config.client_secret.clone(),
            getToken: GetToken {
                code: token_code.to_string(),
            },
        };
        // Create a redacted version for logging
        let redacted_body = TokenRequest {
            uuid: request_body.uuid.clone(),
            key: "***REDACTED***".to_string(),
            getToken: GetToken {
                code: request_body.getToken.code.clone(),
            },
        };
        trace!("[TOKEN] Token request body: {:?}", redacted_body);

        trace!("[TOKEN] Sending token request to: {}", self.config.url);
        let request = self.client
            .post(&self.config.url)
            .json(&request_body);

        trace!("[TOKEN] Full request: {:?}", request);
        let mut response = request.send().await.map_err(|e| {
            trace!("[TOKEN] Token request failed: {}", e);
            AppError::HttpError(format!("Token request failed: {}", e))
        })?;

        let status = response.status();
        let headers = response.headers().clone();
        trace!("[TOKEN] Received response status: {}", status);
        trace!("[TOKEN] Response headers: {:?}", headers);
        
        let body_text = response.text().await.unwrap_or_default();
        trace!("[TOKEN] Full response body: {}", body_text);

        if !status.is_success() {
            trace!("[TOKEN] Error response body: {}", body_text);
            return Err(AppError::HttpError(format!(
                "Token server returned error: {} - {}",
                status, body_text
            )));
        }

        let token_response: TokenResponse = serde_json::from_str(&body_text).map_err(|e| {
            trace!("[TOKEN] Failed to parse token response: {}", e);
            AppError::HttpError(format!("Failed to parse token response: {}", e))
        })?;

        trace!("[TOKEN] Token response parsed successfully: {:?}", token_response);
        Ok(token_response)
    }
}

fn parse_expiry(expiry_str: &str) -> Option<Duration> {
    trace!("Parsing expiry string: {}", expiry_str);
    // Try multiple formats to parse the expiry string
    let formats = [
        "%Y-%m-%d %H:%M:%S%z",   // With full timezone offset (e.g., -0400)
        "%Y-%m-%d %H:%M:%S",      // Without timezone (assume UTC)
        "%Y-%m-%d %H:%M:%S%.f%z", // With fractional seconds
        "%Y-%m-%d %H:%M:%S%.f",   // Fractional seconds without timezone
    ];

    for format in formats.iter() {
        match DateTime::parse_from_str(expiry_str, format) {
            Ok(expiry_time) => {
                let expiry_utc = expiry_time.with_timezone(&Utc);
                let now = Utc::now();
                if expiry_utc > now {
                    let duration = expiry_utc - now;
                    let seconds = duration.num_seconds();
                    let nanoseconds = duration.subsec_nanos();
                    let total_millis = seconds * 1000 + nanoseconds as i64 / 1_000_000;
                    let duration = Duration::from_millis(total_millis as u64);
                    trace!("Token expires in {} seconds ({} ms)", seconds, total_millis);
                    return Some(duration);
                } else {
                    trace!("Token has already expired");
                    return None;
                }
            }
            Err(_) => continue,
        }
    }

    // Handle timezone offsets without colon (e.g., +0400) or with colon (e.g., +04:00)
    if expiry_str.contains('+') || expiry_str.contains('-') {
        let fixed_str = expiry_str
            .replace(" ", "T") // Convert space to T for ISO 8601
            .replace("+", "+")
            .replace("-", "-");
        
        if let Ok(expiry_time) = DateTime::parse_from_rfc3339(&fixed_str) {
            let expiry_utc = expiry_time.with_timezone(&Utc);
            let now = Utc::now();
            if expiry_utc > now {
                let duration = expiry_utc - now;
                let seconds = duration.num_seconds();
                let nanoseconds = duration.subsec_nanos();
                let total_millis = seconds * 1000 + nanoseconds as i64 / 1_000_000;
                let duration = Duration::from_millis(total_millis as u64);
                trace!("Token expires in {} seconds ({} ms)", seconds, total_millis);
                return Some(duration);
            } else {
                trace!("Token has already expired");
                return None;
            }
        }
    }

    trace!("Failed to parse expiry string '{}' with all formats", expiry_str);
    None
}