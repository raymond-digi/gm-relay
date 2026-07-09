use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::{timeout, Duration};
use base64::{engine::general_purpose, Engine as _};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let server_addr = "127.0.0.1:2525";
    let stream = TcpStream::connect(server_addr).await?;
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut response = String::new();

    // Helper function to read multi-line SMTP response
    async fn read_smtp_response<'a>(reader: &'a mut BufReader<tokio::net::tcp::OwnedReadHalf>, response: &'a mut String) -> anyhow::Result<()> {
        response.clear();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).await? == 0 {
                return Err(anyhow::anyhow!("Connection closed by server"));
            }
            *response += &line;
            print!("{}", line);
            
            // Check if this is the last line of the response (starts with response code and space)
            if line.len() >= 4 {
                let code = &line[0..3];
                let next_char = line.chars().nth(3).unwrap_or(' ');
                if next_char == ' ' {
                    return Ok(());
                }
            }
        }
    }

    // Read welcome message with timeout
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;

    // Create auth string for testuser/testpassword
    let username = "testuser";
    let password = "testpassword";
    let auth_string = general_purpose::STANDARD.encode(format!("\0{}\0{}", username, password));

    // Send commands
    // Send EHLO
    write_half.write_all(format!("EHLO mrsdigi.com\r\n").as_bytes()).await?;
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;
    
    // Send AUTH
    write_half.write_all(format!("AUTH PLAIN {}\r\n", auth_string).as_bytes()).await?;
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;
    
    // Send MAIL FROM
    write_half.write_all(format!("MAIL FROM: <info@mrsdigi.com>\r\n").as_bytes()).await?;
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;
    
    // Send RCPT TO
    write_half.write_all(format!("RCPT TO: <raynip@hotmail.com>\r\n").as_bytes()).await?;
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;
    
    // Send DATA
    write_half.write_all(b"DATA\r\n").await?;
    timeout(Duration::from_secs(5), read_smtp_response(&mut reader, &mut response)).await??;
    
    if !response.starts_with("354") {
        eprintln!("Unexpected response after DATA: {}", response.trim());
        return Err(anyhow::anyhow!("SMTP protocol error"));
    }

    // Send email headers and body with dot-stuffing
    let email_content = "Subject: Test Email\r\n\r\nThis is a test email body.\r\n";
    for line in email_content.lines() {
        // Skip empty lines
        if line.is_empty() {
            continue;
        }
        
        let processed_line = if line.starts_with('.') {
            format!(".{}\r\n", line)
        } else {
            format!("{}\r\n", line)
        };
        
        write_half.write_all(processed_line.as_bytes()).await?;
    }
    
    // End email data with <CRLF>.<CRLF>
    write_half.write_all(b".\r\n").await?;
    response.clear();
    reader.read_line(&mut response).await?;
    print!("{}", response);

    // Send QUIT
    write_half.write_all(b"QUIT\r\n").await?;
    response.clear();
    reader.read_line(&mut response).await?;
    print!("{}", response);

    Ok(())
}