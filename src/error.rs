use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("Configuration error: {0}")]
    ConfigError(String),

    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("Parse error: {0}")]
    ParseError(String),

    #[error("Authentication error: {0}")]
    AuthError(String),

    #[error("Protocol error: {0}")]
    ProtocolError(String),

    #[error("SMTP error: {0}")]
    SmtpError(String),

    #[error("HTTP error: {0}")]
    HttpError(String),

    #[error("Token retrieval error: {0}")]
    TokenError(String),

    #[error("Email parsing error: {0}")]
    EmailParseError(String),

    #[error("Server error: {0}")]
    ServerError(String),

    #[error("Client not found: {0}")]
    ClientNotFound(String),

    #[error("Other error: {0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, AppError>;
