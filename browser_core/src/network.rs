use std::time::Duration;
use reqwest::{Client, Url};
use reqwest::header::HeaderMap;
use thiserror::Error;

/// Custom error type for secure network operations.
#[derive(Error, Debug)]
pub enum NetworkError {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),

    #[error("Secure connection required: only HTTPS URLs are allowed")]
    NotHttps,

    #[error("DNS resolution failed: {0}")]
    DnsFailure(String),

    #[error("TLS certificate error (invalid, untrusted, or expired certificate): {0}")]
    TlsCertificateError(String),

    #[error("Connection refused by the host: {0}")]
    ConnectionRefused(String),

    #[error("Connection failed: {0}")]
    ConnectionFailed(String),

    #[error("Request timed out (strict 10-second limit reached)")]
    Timeout,

    #[error("Request failed: {0}")]
    RequestFailed(#[from] reqwest::Error),

    #[error("Failed to read response body: {0}")]
    ResponseBodyError(reqwest::Error),
}

impl NetworkError {
    /// Maps a `reqwest::Error` into our specialized `NetworkError`.
    pub fn from_reqwest_error(err: reqwest::Error) -> Self {
        if err.is_timeout() {
            return Self::Timeout;
        }

        // Build a detailed error message by walking the source chain
        let mut full_err_msg = err.to_string();
        let mut opt_source = std::error::Error::source(&err);
        while let Some(src) = opt_source {
            full_err_msg.push_str(" -> ");
            full_err_msg.push_str(&src.to_string());
            opt_source = src.source();
        }
        let err_str = full_err_msg.to_lowercase();

        // Detect TLS certificate issues
        if err_str.contains("cert") 
            || err_str.contains("tls") 
            || err_str.contains("handshake") 
            || err_str.contains("ssl") 
            || err_str.contains("webpki")
            || err_str.contains("failed to verify certificate")
            || err_str.contains("corrupt message")
            || err_str.contains("invalid content type")
            || err_str.contains("invalidcontenttype")
        {
            return Self::TlsCertificateError(full_err_msg);
        }

        // Detect DNS failures
        if err_str.contains("dns") 
            || err_str.contains("resolve") 
            || err_str.contains("lookup") 
            || err_str.contains("gai")
            || err_str.contains("failed to lookup address")
        {
            return Self::DnsFailure(full_err_msg);
        }

        // Detect Connection Refused
        if err_str.contains("refused") || err_str.contains("connection refused") {
            return Self::ConnectionRefused(full_err_msg);
        }

        // Generic connection failure
        if err.is_connect() {
            return Self::ConnectionFailed(full_err_msg);
        }

        Self::RequestFailed(err)
    }
}

/// Fetches the raw HTML content of an HTTPS URL asynchronously.
///
/// Enforces:
/// 1. Security (HTTPS only)
/// 2. Privacy (No default tracking headers, no cookies)
/// 3. Reliability (Strict 10-second timeout)
pub async fn fetch_secure_html(url: &str) -> Result<String, NetworkError> {
    fetch_secure_html_with_timeout(url, Duration::from_secs(10)).await
}

/// Helper function to fetch secure HTML with a custom timeout.
async fn fetch_secure_html_with_timeout(url: &str, timeout_duration: Duration) -> Result<String, NetworkError> {
    // 1. Validate HTTPS
    let parsed_url = Url::parse(url).map_err(|e| NetworkError::InvalidUrl(e.to_string()))?;
    if parsed_url.scheme() != "https" {
        return Err(NetworkError::NotHttps);
    }

    // 2. Build private client with strict timeout
    let client = Client::builder()
        .default_headers(HeaderMap::new())
        .timeout(timeout_duration)
        .build()
        .map_err(NetworkError::from_reqwest_error)?;

    // 3. Send Request
    let response = client
        .get(parsed_url)
        .send()
        .await
        .map_err(NetworkError::from_reqwest_error)?;

    // 4. Retrieve raw body
    let body = response
        .text()
        .await
        .map_err(NetworkError::ResponseBodyError)?;

    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn test_non_https_url_rejected() {
        let url = "http://example.com";
        let result = fetch_secure_html(url).await;
        assert!(matches!(result, Err(NetworkError::NotHttps)));
    }

    #[tokio::test]
    async fn test_invalid_url_rejected() {
        let url = "not-a-url";
        let result = fetch_secure_html(url).await;
        assert!(matches!(result, Err(NetworkError::InvalidUrl(_))));
    }

    #[tokio::test]
    async fn test_inspect_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 1024];
            let n = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]);
            request.to_string()
        });

        let client = Client::builder()
            .default_headers(HeaderMap::new())
            .build()
            .unwrap();

        let _ = client.get(format!("http://{}", addr)).send().await;

        let request_headers = handle.await.unwrap();
        println!("Raw HTTP Request:\n{}", request_headers);

        assert!(!request_headers.to_lowercase().contains("user-agent"));
        assert!(!request_headers.to_lowercase().contains("referer"));
        assert!(!request_headers.to_lowercase().contains("cookie"));
    }

    // DNS Failure Test (Ignored by default for offline builds, but runs locally/CI if connected)
    #[tokio::test]
    #[ignore]
    async fn test_dns_failure() {
        let url = "https://this-domain-does-not-exist-at-all-123456789.com";
        let result = fetch_secure_html(url).await;
        assert!(matches!(result, Err(NetworkError::DnsFailure(_))), "Expected DnsFailure, got {:?}", result);
    }

    // TLS Certificate Failure Test (Ignored by default)
    #[tokio::test]
    #[ignore]
    async fn test_expired_tls_failure() {
        let url = "https://expired.badssl.com/";
        let result = fetch_secure_html(url).await;
        assert!(
            matches!(result, Err(NetworkError::TlsCertificateError(_)) | Err(NetworkError::Timeout)),
            "Expected TlsCertificateError or Timeout, got {:?}", result
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_self_signed_tls_failure() {
        let url = "https://self-signed.badssl.com/";
        let result = fetch_secure_html(url).await;
        assert!(
            matches!(result, Err(NetworkError::TlsCertificateError(_)) | Err(NetworkError::Timeout)),
            "Expected TlsCertificateError or Timeout, got {:?}", result
        );
    }

    // Local TLS Handshake Failure Test (Runs offline and is 100% reliable)
    #[tokio::test]
    async fn test_tls_handshake_failure_local() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // Spawn a local TCP server that accepts the connection and returns plain non-TLS text
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
            }
        });

        let url = format!("https://{}", addr);
        let result = fetch_secure_html(&url).await;

        // Since the server sends non-TLS data, rustls must fail the handshake
        assert!(
            matches!(result, Err(NetworkError::TlsCertificateError(_))),
            "Expected TlsCertificateError, got {:?}", result
        );
    }

    // Connection Refused Test (Uses a port that is highly likely to be closed)
    #[tokio::test]
    async fn test_connection_refused() {
        // We target localhost on a port we didn't bind
        let url = "https://127.0.0.1:54321";
        let result = fetch_secure_html(url).await;
        assert!(
            matches!(result, Err(NetworkError::ConnectionRefused(_)) | Err(NetworkError::ConnectionFailed(_))),
            "Expected ConnectionRefused or ConnectionFailed, got {:?}", result
        );
    }

    // Timeout Test (Configures a client with a micro-timeout of 1 millisecond)
    #[tokio::test]
    async fn test_timeout_triggered() {
        // Any request should timeout with a 1 microsecond/millisecond duration
        let url = "https://example.com";
        let result = fetch_secure_html_with_timeout(url, Duration::from_nanos(1)).await;
        assert!(matches!(result, Err(NetworkError::Timeout)), "Expected Timeout error, got {:?}", result);
    }
}
