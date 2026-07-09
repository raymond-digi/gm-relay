use crate::auth::AuthManager;
use crate::config::Config;
use crate::error::{AppError, Result};
use crate::forward::Forwarder;
pub mod session;
use session::Session;
pub use session::EmailData;
use chrono;
use log::{info, error, debug, trace, warn};
use tokio::{fs, net::{TcpListener, TcpStream}};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use std::sync::Arc;
use tokio::sync::Mutex;
use base64::engine::Engine as _;
use base64::engine::general_purpose::STANDARD;

pub async fn start(config: Config) -> Result<()> {
    let addr = format!("{}:{}", config.server.host, config.server.port);
    info!("Starting SMTP server on {}", addr);
    
    let listener = match TcpListener::bind(&addr).await {
        Ok(l) => {
            info!("Successfully bound to {}", addr);
            l
        }
        Err(e) => {
            error!("Failed to bind to {}: {:?}", addr, e);
            return Err(e.into());
        }
    };
    
    let auth_manager = Arc::new(Mutex::new(AuthManager::new(&config)));
    let forwarder = Arc::new(Forwarder::new(auth_manager.clone(), config.clone()));

    info!("Server is ready to accept connections");
    while let Ok((stream, addr)) = listener.accept().await {
        info!("Accepted connection from: {:?}", addr);
        let forwarder = forwarder.clone();
        let auth_manager = auth_manager.clone();
        
        tokio::spawn(handle_connection(stream, forwarder, auth_manager, config.clone(), addr));
    }
    info!("Server is shutting down");
    
    Ok(())
}

async fn handle_connection(
    stream: TcpStream,
    forwarder: Arc<Forwarder>,
    auth_manager: Arc<Mutex<AuthManager>>,
    config: Config,
    addr: std::net::SocketAddr
) -> Result<()> {
    // Split stream into separate read/write halves
    let (read_half, write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);
    let mut writer = write_half;
    
    // Send welcome banner
    writer.write_all(format!("220 {} ESMTP GM Relay\r\n", config.server.host).as_bytes()).await?;
    debug!("Sent welcome banner with FQDN: {}", config.server.host);
    
    let mut session = Session::new();
    let mut line = String::new();
    
    // Read SMTP commands line by line
    while reader.read_line(&mut line).await? > 0 {
        // Handle dot-stuffing during DATA mode
        if session.state == session::SessionState::DataMode {
            // Check for end of data marker (single dot)
            if line.trim_end() == "." {
                debug!("End of DATA marker received");
                let user = session.current_user.clone();
                if let Some(user) = user {
                    // Clone content before moving email_data
                    let email_data = session.finish_data().map_err(|e| {
                        error!("Error finishing data for user {}: {}", user, e);
                        AppError::ProtocolError("Failed to finish data".into())
                    })?;
                    
                    // Clone content before moving email_data
                    let content = email_data.content.clone();
                    match forwarder.forward_email(email_data, &user).await {
                        Ok(_) => {
                            info!("Email forwarded successfully for {}", user);
                            writer.write_all(b"250 Message accepted\r\n").await?;
                        },
                        Err(e) => {
                            error!("Forwarding failed for {}: {}", user, e);
                            writer.write_all(b"554 Transaction failed\r\n").await?;
                        }
                    }
                    
                    // Log raw input for debugging using cloned content
                    // Save raw email content for debugging
                    let debug_path = format!("input_{}.eml", chrono::Utc::now().timestamp());
                    if let Err(e) = tokio::fs::write(&debug_path, &content).await {
                        error!("Failed to save input debug file: {}", e);
                    } else {
                        debug!("Saved raw input to: {}", debug_path);
                    }
                } else {
                    warn!("DATA finished without authenticated user");
                    writer.write_all(b"503 Need authentication first\r\n").await?;
                }
                line.clear();
                continue;
            }
            
            // Remove dot-stuffing (RFC 5321 Section 4.5.2)
            let processed_line = if line.starts_with("..") {
                &line[1..]
            } else {
                &line[..]
            };
            
            // Add processed data to session
            if let Err(e) = session.add_data(processed_line.as_bytes()) {
                error!("Error adding DATA: {}", e);
                writer.write_all(format!("554 {}\r\n", e).as_bytes()).await?;
                session.reset_transaction();
            }
            line.clear();
            continue;
        }
        
        // For non-DATA commands, process normally
        let command = line.trim_end().to_string();
        line.clear();
        debug!("Processing command: [State {:?}] [Auth {}] -> {}",
            session.state,
            session.current_user.as_ref().map_or("no", |_| "yes"),
            command);
        
        // Process command and get response
        let response = match command.as_str() {
            "STARTTLS" => {
                // TODO: Implement STARTTLS support
                "502 TLS not implemented\r\n".to_string()
            },
            cmd if cmd.starts_with("HELO") || cmd.starts_with("EHLO") => {
                let command_type = if cmd.starts_with("EHLO") { "EHLO" } else { "HELO" };
                if let Some(domain) = cmd.split_whitespace().nth(1) {
                    info!("{} received from {}", command_type, domain);
                    if command_type == "EHLO" {
                        session.handle_ehlo(domain).unwrap_or_else(|e| format!("500 {}\r\n", e))
                    } else {
                        session.handle_helo(domain).unwrap_or_else(|e| format!("500 {}\r\n", e))
                    }
                } else {
                    warn!("Invalid {} command format", command_type);
                    format!("501 Syntax error in {} command\r\n", command_type)
                }
            },
            cmd if cmd.starts_with("AUTH PLAIN") => {
                if !matches!(session.state, session::SessionState::HeloReceived) {
                    warn!("AUTH attempted before EHLO/HELO");
                    return Err(AppError::ProtocolError("Authentication attempted before EHLO".into()));
                }
                let parts: Vec<&str> = cmd.splitn(3, ' ').collect();
                let mut response = String::new();
                let credentials_b64;
                info!("Starting PLAIN authentication");
                
                // Two-step PLAIN authentication (server challenge)
                if parts.len() == 2 {
                    debug!("Using two-step PLAIN authentication");
                    // Send challenge
                    writer.write_all(b"334 \r\n").await?;
                    debug!("Sent PLAIN challenge for two-step authentication");

                    // Read next line with credentials
                    let mut auth_line = String::new();
                    if reader.read_line(&mut auth_line).await? == 0 {
                        return Err(AppError::ProtocolError("Connection closed during authentication".into()));
                    }
                    credentials_b64 = auth_line.trim_end().to_string();
                    debug!("Received credentials in two-step PLAIN ({} bytes)", credentials_b64.len());
                }
                // Single-step PLAIN authentication
                else if parts.len() >= 3 {
                    debug!("Using single-step PLAIN authentication");
                    credentials_b64 = parts[2].to_string();
                    debug!("Credentials length: {} bytes", credentials_b64.len());
                }
                else {
                    response = "501 Invalid syntax\r\n".to_string();
                    writer.write_all(response.as_bytes()).await?;
                    continue;
                }

                // Process credentials
                match STANDARD.decode(&credentials_b64) {
                    Ok(credentials) => {
                        debug!("Successfully decoded base64 credentials");
                        let cred_str = String::from_utf8_lossy(&credentials);
                        let cred_parts: Vec<&str> = cred_str.split('\0').collect();

                        if cred_parts.len() >= 3 {
                            let username = cred_parts[1];
                            let password = cred_parts[2];
                            debug!("Credentials format valid for user: {}", username);
                            // SECURITY: Never log raw credentials - only show credential presence
                            trace!("Authentication attempt for {} (password: {})", username, if password.is_empty() { "empty" } else { "present" });
                            
                            let manager = auth_manager.lock().await;
                            match manager.authenticate_client(username, password).await {
                                Ok(_) => {
                                    session.set_authenticated(username.to_string());
                                    response = "235 Authentication successful\r\n".to_string();
                                    info!("Authentication successful for {}", username);
                                },
                                Err(e) => {
                                    error!("Authentication failed for {}: {}. Source: {}", username, e, addr);
                                    response = "535 Authentication failed\r\n".to_string();
                                }
                            }
                        } else {
                            debug!("Invalid PLAIN credentials format: expected 3 parts, got {}", cred_parts.len());
                            response = "535 Invalid credentials format\r\n".to_string();
                        }
                    },
                    Err(e) => {
                        warn!("Failed to decode base64 credentials: {:?}", e);
                        response = "535 Invalid base64 encoding\r\n".to_string();
                    }
                }
                response
            },
            cmd if cmd.starts_with("MAIL FROM:") => {
                if session.state != session::SessionState::HeloReceived &&
                   session.state != session::SessionState::Authenticated {
                    warn!("MAIL FROM rejected in state {:?}", session.state);
                    "503 Bad sequence of commands (EHLO/HELO required first)\r\n".to_string()
                } else if let Some(addr) = extract_address(cmd) {
                    session.handle_mail(&addr).unwrap_or_else(|e| format!("500 {}\r\n", e))
                } else {
                    "501 Syntax error in MAIL command\r\n".to_string()
                }
            },
            cmd if cmd.starts_with("RCPT TO:") => {
                if session.state != session::SessionState::MailFromReceived &&
                   session.state != session::SessionState::RcptToReceived &&
                   session.state != session::SessionState::Authenticated {
                    warn!("RCPT TO rejected in state {:?}", session.state);
                    "503 Bad sequence of commands (MAIL FROM required first)\r\n".to_string()
                } else if let Some(addr) = extract_address(cmd) {
                    session.handle_rcpt(&addr).unwrap_or_else(|e| format!("500 {}\r\n", e))
                } else {
                    "501 Syntax error in RCPT command\r\n".to_string()
                }
            },
            "DATA" => {
                if session.state != session::SessionState::RcptToReceived {
                    warn!("DATA rejected in state {:?}", session.state);
                    "503 Bad sequence of commands (RCPT TO required first)\r\n".to_string()
                } else {
                    info!("Entering DATA mode for email from {:?} to {:?} recipients",
                        session.from, session.to.len());
                    session.handle_data().unwrap_or_else(|e| format!("500 {}\r\n", e))
                }
            },
            "LISTCLIENTS" => {
                let manager = auth_manager.lock().await;
                let clients: Vec<String> = manager.client_credentials.keys().cloned().collect();
                format!("250 Clients: {}\r\n", clients.join(", "))
            },
            "NOOP" => "250 OK\r\n".to_string(),
            "QUIT" => {
                session.reset_transaction();
                writer.write_all(b"221 Bye\r\n").await?;
                return Ok(());
            },
            "RSET" => {
                session.reset_transaction();
                debug!("Session reset, state: {:?}", session.state);
                "250 OK\r\n".to_string()
            },
            _ => "502 Command not implemented\r\n".to_string(),
        };
        
        // Send response with CRLF terminator
        let response_code = response.split_whitespace().next().unwrap_or("");
        trace!("Responding: {} -> {}", response_code, response.trim());
        let full_response = format!("{}\r\n", response.trim());
        trace!("Raw response: {:?} ({} bytes)", full_response, full_response.len());
        writer.write_all(full_response.as_bytes()).await?;
    }
    
    Ok(())
}

fn extract_address(cmd: &str) -> Option<String> {
    trace!("Parsing address from: {}", cmd);
    cmd.find('<')
        .and_then(|start| cmd[start+1..].find('>').map(|end| (start, start+1+end)))
        .map(|(start, end)| {
            let addr = cmd[start+1..end].to_string();
            trace!("Extracted address: {}", addr);
            addr
        })
}