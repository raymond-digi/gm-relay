use crate::auth::AuthManager;
use crate::config::Config;
use crate::error::{AppError, Result};
use crate::server::EmailData;
use base64::{engine::general_purpose, Engine as _};
use log::{info, error, trace, debug, warn};
use reqwest;
use mailparse::{parse_mail, MailHeaderMap};
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct Forwarder {
    auth_manager: Arc<Mutex<AuthManager>>,
    config: Config,
}

impl Forwarder {
    pub fn new(auth_manager: Arc<Mutex<AuthManager>>, config: Config) -> Self {
        Self {
            auth_manager,
            config,
        }
    }

    /// For testing: get access to auth manager
    pub fn auth_manager(&self) -> &Arc<Mutex<AuthManager>> {
        &self.auth_manager
    }

    pub async fn forward_email(&self, email_data: EmailData, username: &str) -> Result<()> {
        info!("Forwarding email for user: {}", username);
        trace!("Email content length: {} bytes", email_data.content.len());

        // Parse the email to extract necessary information
        let parsed_email = parse_mail(&email_data.content)
            .map_err(|e| AppError::ParseError(format!("Failed to parse email: {}", e)))?;

        // Log all headers for debugging
        trace!("Email headers:");
        for header in &parsed_email.headers {
            trace!("  {}: {}", header.get_key(), header.get_value());
        }

        let subject = parsed_email
            .headers
            .get_first_header("Subject")
            .map(|h| h.get_value())
            .unwrap_or_else(|| "No Subject".to_string());

        // Use envelope info when headers are missing
        let from = match parsed_email.headers.get_first_header("From") {
            Some(h) => h.get_value(),
            None => {
                warn!("From header not found in email. Using envelope from: {:?}", email_data.from);
                email_data.from.clone().unwrap_or_else(|| "unknown@example.com".to_string())
            }
        };

        // Use first recipient in envelope when To header is missing
        let to = match parsed_email.headers.get_first_header("To") {
            Some(h) => h.get_value(),
            None => {
                warn!("To header not found in email. Using first envelope to: {:?}", email_data.to);
                email_data.to.first().cloned().unwrap_or_else(|| "forward@example.com".to_string())
            }
        };

        info!("Email subject: {}, from: {}, to: {}", subject, from, to);
        
        // Log sample content for debugging
        trace!("First 100 bytes of email content: {:?}",
            String::from_utf8_lossy(&email_data.content[..email_data.content.len().min(100)]));

        // Retrieve access token using the auth manager
        trace!("Acquiring auth manager lock for user: {}", username);
        let mut auth_manager = self.auth_manager.lock().await;
        trace!("Auth manager lock acquired for user: {}", username);
        
        trace!("Retrieving access token for user: {}", username);
        let access_token = auth_manager.get_access_token_for_username(username).await?;
        trace!("Access token retrieved for user: {}", username);

        // Get client config to get relay_to email
        let client = auth_manager.client_credentials.get(username)
            .ok_or_else(|| AppError::ConfigError(format!("Client '{}' not found", username)))?;
        let email = client.relay_to.clone();
        // Clone values for potential error reporting
        let error_email = email.clone();
        let error_subject = subject.clone();
        let error_to = to.clone();

        // Reconstruct headers with proper ordering
        let mut headers = String::new();
        headers.push_str(&format!("From: <{}>\r\n", from));
        headers.push_str(&format!("To: <{}>\r\n", to));
        
        // Preserve other headers except From/To we already set
        for header in &parsed_email.headers {
            let key = header.get_key();
            if key != "From" && key != "To" {
                headers.push_str(&format!("{}: {}\r\n", key, header.get_value()));
            }
        }

        // Rebuild message bytes with proper headers and body
        let body = parsed_email.get_body_raw().map_err(|e|
            AppError::ParseError(format!("Failed to get email body: {}", e)))?;
        let mut raw_message = headers.into_bytes();
        raw_message.extend(b"\r\n");  // Header/body separator
        raw_message.extend(body);
        
        // Validate and repair MIME structure
        let processed_message = if !raw_message.windows(12).any(|w| w == b"Content-Type") {
            warn!("Missing Content-Type - adding multipart/mixed");
            let boundary = format!("_boundary_{}", uuid::Uuid::new_v4());
            let mut new_msg = format!(
                "Content-Type: multipart/mixed; boundary=\"{}\"\r\n\r\n--{}--\r\n",
                boundary, boundary
            ).into_bytes();
            new_msg.splice(..0, raw_message);
            new_msg
        } else if !raw_message.windows(9).any(|w| w == b"boundary=") {
            warn!("Missing MIME boundary - adding new boundary");
            let boundary = format!("_boundary_{}", uuid::Uuid::new_v4());
            let ct_header = format!(
                "Content-Type: multipart/mixed; boundary=\"{}\"\r\n",
                boundary
            );
            let mut new_msg = ct_header.into_bytes();
            new_msg.extend(raw_message);
            new_msg.extend(format!("\r\n--{}--\r\n", boundary).into_bytes());
            new_msg
        } else {
            raw_message
        };

        // Save processed output for debugging
        let debug_path = format!("output_{}.eml", chrono::Utc::now().timestamp());
        if let Err(e) = tokio::fs::write(&debug_path, &processed_message).await {
            error!("Failed to save output debug file: {}", e);
        } else {
            debug!("Saved processed email to: {}", debug_path);
        }

        // Base64 encode the message as required by Gmail API
        let base64_message = general_purpose::URL_SAFE_NO_PAD.encode(processed_message);

        trace!("Creating SMTP credentials for user: {}", username);
        // Format XOAUTH2 token string with required control characters
        let token_string = format!("user={}\x01auth=Bearer {}\x01\x01", email, access_token);
        // Use STANDARD_NO_PAD as required by XOAUTH2 specification
        let xoauth2_token = general_purpose::STANDARD_NO_PAD.encode(token_string);

        trace!("Sending email via Gmail API for user: {}", username);
        let client = reqwest::Client::new();
        let request_builder = client
            .post("https://gmail.googleapis.com/gmail/v1/users/me/messages/send")
            .bearer_auth(&access_token)
            .json(&serde_json::json!({ "raw": base64_message }));
        
        trace!("HTTP POST request headers:");
        trace!("Authorization: Bearer {}", access_token);
        trace!("Content-Type: application/json");
        trace!("Request body (truncated): {}...", &base64_message[..base64_message.len().min(100)]);
        
        let response = request_builder
            .send()
            .await
            .map_err(|e| AppError::SmtpError(format!("HTTP request failed: {}", e)))?;

        if response.status().is_success() {
            info!("Email forwarded successfully via Gmail API for user: {}", username);
            Ok(())
        } else {
            let status = response.status();
            let body = response.text().await.unwrap_or_else(|_| "Failed to read response body".to_string());
            error!("Gmail API error for user {}: Status {} - {}", username, status, body);
            let detailed_error = format!(
                "Gmail API error: Status {}. Email: {}, To: {}, Subject: {}",
                status, error_email, error_to, error_subject
            );
            Err(AppError::SmtpError(detailed_error))
        }
    }
}

// Helper function for backward compatibility
pub async fn forward_email(config: &Config, email_data: EmailData, username: &str) -> Result<()> {
    let auth_manager = Arc::new(Mutex::new(AuthManager::new(config)));
    let forwarder = Forwarder::new(auth_manager, config.clone());
    forwarder.forward_email(email_data, username).await
}