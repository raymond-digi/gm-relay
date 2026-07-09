# GM Relay - Gmail Forwarding Proxy

A Rust-based SMTP server that acts as a relay for forwarding emails to Gmail using OAuth2 authentication. Clients authenticate with username/password credentials, which are mapped to token codes in the configuration. These token codes are used to retrieve Gmail access tokens from an external token server.

## Features

- **SMTP Server**: Listens for incoming emails with authentication support
- **Client Authentication**: Username/password authentication mapped to token codes
- **Token Retrieval**: HTTP POST requests to external server for Gmail access tokens
- **Email Forwarding**: Forwards emails to Gmail using OAuth2 authentication
- **Security**: Password hashing with bcrypt, TLS encryption for SMTP

## Architecture

1. **SMTP Server**: Accepts emails from clients with authentication
2. **Auth Manager**: Handles client authentication and token code mapping
3. **Token Client**: Retrieves access tokens from external token server
4. **Forwarder**: Sends emails to Gmail using OAuth2 credentials

## Configuration

Create a `config.toml` file based on the example configuration:

```toml
[server]
port = 587
host = "0.0.0.0"
require_auth = true

# Token server configuration for retrieving access tokens
[token_server]
url = "https://your-token-server.com/token"
method = "POST"

# Client credentials that will authenticate to this SMTP server
[clients]
[clients.user1]
username = "client1"
password = "password1"  # Will be hashed automatically on first run
token_code = "code_for_user1"

[clients.user2]
username = "client2"
password = "password2"
token_code = "code_for_user2"

# Optional: Token server authentication if required
[token_auth]
username = "token_server_user"
password = "token_server_password"

[logging]
level = "info"
```

### Configuration Details

- **server**: SMTP server settings
  - `port`: Port to listen on (default: 587)
  - `host`: Host address to bind to (default: 0.0.0.0)
  - `require_auth`: Whether client authentication is required

- **token_server**: External token server configuration
  - `url`: Endpoint URL for token retrieval
  - `method`: HTTP method (POST recommended)

- **clients**: Client authentication credentials
  - Each client has a unique section with username, password, and token_code
  - Passwords are hashed with bcrypt on first run for security

- **token_auth**: Optional credentials for token server authentication
  - Only required if your token server requires authentication

- **logging**: Logging configuration
  - `level`: Log level (debug, info, warn, error)

## Installation

1. Clone the repository:
```bash
git clone <repository-url>
cd gm-relay
```

2. Build the project:
```bash
cargo build --release
```

3. Create a configuration file:
```bash
cp config/example.toml config.toml
# Edit config.toml with your settings
```

4. Run the server:
```bash
cargo run --release
```

## Usage

1. Configure your email client to use the GM Relay server as the SMTP server
2. Use the client credentials from your config.toml for authentication
3. Emails will be forwarded to Gmail using the retrieved access tokens

## Token Server Requirements

Your external token server should:
- Accept HTTP POST requests with a JSON body containing the token code
- Return a JSON response with the access token:
```json
{
  "access_token": "your_gmail_access_token",
  "expires_in": 3600
}
```

## Security Notes

- Passwords are hashed with bcrypt (cost 12) on server startup
- Always use TLS for production deployments
- Keep your configuration file secure and never commit it to version control
- Rotate token codes and passwords regularly

## Development

The project is built with Rust and uses async/await with Tokio. Key dependencies:

- `lettre`: For email sending with OAuth2 support
- `smtp-server`: For SMTP server functionality
- `reqwest`: For HTTP client operations
- `bcrypt`: For password hashing
- `config`: For configuration management

## License

MIT License - see LICENSE file for details.