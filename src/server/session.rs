use crate::error::{AppError, Result};
use std::collections::VecDeque;
use log::{debug, trace, info};

/// Represents the complete email data including content and envelope information
#[derive(Debug)]
pub struct EmailData {
    pub content: Vec<u8>,
    pub from: Option<String>,
    pub to: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum SessionState {
    Ready,
    HeloReceived,
    MailFromReceived,
    RcptToReceived,
    DataMode,
    Authenticated,
}

pub struct Session {
    pub state: SessionState,
    pub current_user: Option<String>,
    pub from: Option<String>,
    pub to: VecDeque<String>,
    pub data: Vec<u8>,
    pub data_size: usize,
}

impl Session {
    const MAX_DATA_SIZE: usize = 10 * 1024 * 1024; // 10MB
    const MAX_RECIPIENTS: usize = 100;
    const LINE_MAX_LENGTH: usize = 998;

    pub fn new() -> Self {
        Session {
            state: SessionState::Ready,
            current_user: None,
            from: None,
            to: VecDeque::new(),
            data: Vec::new(),
            data_size: 0,
        }
    }

    pub fn handle_helo(&mut self, domain: &str) -> Result<String> {
        self.state = SessionState::HeloReceived;
        debug!("Session state transition: Ready -> HeloReceived (HELO from {})", domain);
        Ok(format!("250 Hello {}, ready for mail\r\n", domain))
    }

    pub fn reset_transaction(&mut self) {
        self.state = SessionState::Ready;
        self.from = None;
        self.to.clear();
        self.data.clear();
        self.data_size = 0;
        if self.current_user.is_some() {
            self.state = SessionState::Authenticated;
        } else {
            self.state = SessionState::HeloReceived;
        }
    }

    pub fn handle_ehlo(&mut self, domain: &str) -> Result<String> {
        debug!("EHLO received for domain: {}", domain);
        // Allow EHLO in any state as per RFC 5321
        self.state = SessionState::HeloReceived;
        debug!("Session state transition: -> HeloReceived (EHLO from {})", domain);
        let response = format!(
            "250-Hello {}\r\n\
             250-AUTH PLAIN\r\n\
             250-RCPT TO\r\n\
             250 SIZE 1000000\r\n",
            domain
        );
        debug!("EHLO Response: {:?}", response.replace("\r\n", " "));
        Ok(response)
    }

    pub fn set_authenticated(&mut self, username: String) {
        trace!("Authenticating user: {}", username);
        self.current_user = Some(username.clone());
        self.state = SessionState::Authenticated;
        info!("User {} authenticated successfully", username);
        debug!("Session state transition: HeloReceived -> Authenticated");
    }

    pub fn handle_mail(&mut self, from: &str) -> Result<String> {
        debug!("MAIL FROM: {}", from);
        if self.state != SessionState::HeloReceived &&
           self.state != SessionState::Authenticated {
            debug!("MAIL in unexpected state: {:?}", self.state);
            return Err(AppError::ProtocolError("MAIL requires EHLO and authentication".into()));
        }
        if self.current_user.is_none() {
            return Err(AppError::ProtocolError("Authentication required".into()));
        }
        self.from = Some(from.to_string());
        self.state = SessionState::MailFromReceived;
        debug!("Session state transition: {:?} -> MailFromReceived (MAIL FROM: {})", self.state, from);
        Ok("250 OK\r\n".into())
    }

    pub fn handle_rcpt(&mut self, to: &str) -> Result<String> {
        debug!("RCPT TO: {}", to);
        if self.state != SessionState::MailFromReceived && self.state != SessionState::RcptToReceived {
            debug!("RCPT in unexpected state: {:?}", self.state);
            return Err(AppError::ProtocolError("RCPT requires MAIL first".into()));
        }
        
        if self.to.len() >= Self::MAX_RECIPIENTS {
            debug!("Too many recipients: {}", self.to.len());
            return Err(AppError::ProtocolError("Too many recipients".into()));
        }
        
        self.to.push_back(to.to_string());
        
        // Only transition to RecipientsReceived if coming from MailReceived
        if self.state == SessionState::MailFromReceived {
            self.state = SessionState::RcptToReceived;
            debug!("Session state transition: MailFromReceived -> RcptToReceived (first RCPT TO: {})", to);
        } else {
            debug!("Additional recipient added: {}", to);
        }
        
        Ok("250 OK\r\n".into())
    }

    pub fn handle_data(&mut self) -> Result<String> {
        debug!("DATA command received. Current state: {:?}", self.state);
        if self.state != SessionState::RcptToReceived {
            debug!("DATA in unexpected state: {:?}", self.state);
            return Err(AppError::ProtocolError("DATA requires recipients".into()));
        }
        
        // Check message size limits before entering data mode
        if self.data_size > Self::MAX_DATA_SIZE {
            debug!("Message too large before DATA: {} > {}", self.data_size, Self::MAX_DATA_SIZE);
            return Err(AppError::ProtocolError("Message too large".into()));
        }
        
        self.state = SessionState::DataMode;
        debug!("Session state transition: RcptToReceived -> DataMode");
        Ok("354 Start mail input; end with <CRLF>.<CRLF>\r\n".into())
    }

    pub fn add_data(&mut self, line: &[u8]) -> Result<()> {
        trace!("Adding data line: {} bytes. Current state: {:?}", line.len(), self.state);
        if self.state != SessionState::DataMode {
            trace!("add_data called outside DataMode: {:?}", self.state);
            return Err(AppError::ProtocolError("Not in data mode".into()));
        }
        
        if line.len() > Self::LINE_MAX_LENGTH {
            trace!("Line too long: {} > {}", line.len(), Self::LINE_MAX_LENGTH);
            return Err(AppError::ProtocolError("Line too long".into()));
        }
        
        if self.data_size + line.len() + 2 > Self::MAX_DATA_SIZE {
            trace!("Message too large: {} > {}", self.data_size + line.len() + 2, Self::MAX_DATA_SIZE);
            return Err(AppError::ProtocolError("Message too large".into()));
        }
        
        self.data.extend_from_slice(line);
        self.data.extend_from_slice(b"\r\n");
        self.data_size += line.len() + 2;
        trace!("Data size now: {} bytes", self.data_size);
        Ok(())
    }

    pub fn finish_data(&mut self) -> Result<EmailData> {
        trace!("Finishing data collection, total size: {} bytes", self.data_size);
        if self.state != SessionState::DataMode {
            trace!("finish_data called outside DataMode: {:?}", self.state);
            return Err(AppError::ProtocolError("Not in data mode".into()));
        }
        
        let content = std::mem::take(&mut self.data);
        let from = self.from.clone();
        let to = self.to.iter().cloned().collect();
        self.data_size = 0;
        self.reset_transaction();
        debug!("Transaction reset after data collection ({} bytes processed)", content.len());
        Ok(EmailData { content, from, to })
    }
}