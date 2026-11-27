//! Verified TLS/WSS, including explicitly configured HTTP CONNECT proxies.
use crate::RuntimeError;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    tungstenite::{client::IntoClientRequest, http::HeaderValue, protocol::WebSocketConfig},
    WebSocketStream,
};
use tokio_util::sync::CancellationToken;

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub(crate) type Socket = WebSocketStream<Box<dyn Io>>;
fn tls_config(ca: Option<&Path>) -> Result<Arc<rustls::ClientConfig>, RuntimeError> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(ca) = ca {
        let bytes = crate::files::read(ca, 1048576).map_err(|_| RuntimeError::Network)?;
        let certificates = rustls_pemfile::certs(&mut bytes.as_slice())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| RuntimeError::Network)?;
        if certificates.is_empty() {
            return Err(RuntimeError::Network);
        }
        for certificate in certificates {
            roots.add(certificate).map_err(|_| RuntimeError::Network)?;
        }
    } else {
        for certificate in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(certificate);
        }
        if roots.is_empty() {
            return Err(RuntimeError::Network);
        }
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| RuntimeError::Network)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}
async fn tls(
    stream: Box<dyn Io>,
    host: &str,
    ca: Option<&Path>,
) -> Result<Box<dyn Io>, RuntimeError> {
    let ca = ca.map(Path::to_path_buf);
    let config = tokio::task::spawn_blocking(move || tls_config(ca.as_deref()))
        .await
        .map_err(|_| RuntimeError::Network)??;
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| RuntimeError::Network)?;
    let stream = TlsConnector::from(config)
        .connect(name, stream)
        .await
        .map_err(|_| RuntimeError::Network)?;
    Ok(Box::new(stream))
}
fn proxy_for(url: &url::Url) -> Result<Option<url::Url>, RuntimeError> {
    let host = url
        .host_str()
        .ok_or(RuntimeError::Network)?
        .trim_matches(['[', ']']);
    if host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    {
        return Ok(None);
    }
    let bypass = std::env::var("NO_PROXY")
        .or_else(|_| std::env::var("no_proxy"))
        .unwrap_or_default();
    if bypass.split(',').map(str::trim).any(|entry| {
        entry == "*"
            || entry.trim_start_matches('.').eq_ignore_ascii_case(host)
            || (!entry.is_empty()
                && host.to_lowercase().ends_with(&format!(
                    ".{}",
                    entry.trim_start_matches('.').to_lowercase()
                )))
    }) {
        return Ok(None);
    }
    for variable in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "DSH_HTTP_PROXY",
    ] {
        if let Ok(value) = std::env::var(variable) {
            if !value.is_empty() {
                let proxy = url::Url::parse(&value).map_err(|_| RuntimeError::Network)?;
                if !["http", "https"].contains(&proxy.scheme()) {
                    return Err(RuntimeError::Network);
                }
                return Ok(Some(proxy));
            }
        }
    }
    Ok(None)
}
async fn stream(url: &url::Url) -> Result<Box<dyn Io>, RuntimeError> {
    let host = url
        .host_str()
        .ok_or(RuntimeError::Network)?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or(RuntimeError::Network)?;
    let Some(proxy) = proxy_for(url)? else {
        return Ok(Box::new(
            tokio::net::TcpStream::connect((host, port))
                .await
                .map_err(|_| RuntimeError::Network)?,
        ));
    };
    let proxy_host = proxy.host_str().ok_or(RuntimeError::Network)?;
    let proxy_port = proxy.port_or_known_default().ok_or(RuntimeError::Network)?;
    let mut stream: Box<dyn Io> = Box::new(
        tokio::net::TcpStream::connect((proxy_host, proxy_port))
            .await
            .map_err(|_| RuntimeError::Network)?,
    );
    if proxy.scheme() == "https" {
        stream = tls(stream, proxy_host, None).await?;
    }
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut connect = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if !proxy.username().is_empty() {
        connect.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            STANDARD.encode(format!(
                "{}:{}",
                decode(proxy.username())?,
                decode(proxy.password().unwrap_or(""))?
            ))
        ));
    }
    connect.push_str("\r\n");
    stream
        .write_all(connect.as_bytes())
        .await
        .map_err(|_| RuntimeError::Network)?;
    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        if response.len() >= 8192 {
            return Err(RuntimeError::Network);
        }
        let mut byte = [0];
        stream
            .read_exact(&mut byte)
            .await
            .map_err(|_| RuntimeError::Network)?;
        response.push(byte[0]);
    }
    if !response.starts_with(b"HTTP/1.1 200 ") && !response.starts_with(b"HTTP/1.0 200 ") {
        return Err(RuntimeError::Network);
    }
    Ok(stream)
}
fn decode(text: &str) -> Result<String, RuntimeError> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let a = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or(RuntimeError::Network)?;
            let b = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or(RuntimeError::Network)?;
            out.push((a * 16 + b) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| RuntimeError::Network)
}
pub(crate) async fn connect(
    origin: &str,
    path: &str,
    authorization: &str,
    ca: Option<&Path>,
    limit: usize,
    stop: &CancellationToken,
) -> Result<Socket, RuntimeError> {
    let work = async {
        let host = origin
            .strip_prefix("https://")
            .ok_or(RuntimeError::Network)?;
        let url =
            url::Url::parse(&format!("wss://{host}{path}")).map_err(|_| RuntimeError::Network)?;
        let host = url
            .host_str()
            .ok_or(RuntimeError::Network)?
            .trim_matches(['[', ']']);
        let stream = stream(&url).await?;
        let stream = tls(stream, host, ca).await?;
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| RuntimeError::Network)?;
        request.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(authorization).map_err(|_| RuntimeError::Network)?,
        );
        let config = WebSocketConfig::default()
            .max_message_size(Some(limit))
            .max_frame_size(Some(limit));
        let (socket, _) =
            tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                .await
                .map_err(|_| RuntimeError::Network)?;
        Ok(socket)
    };
    tokio::select! {_=stop.cancelled()=>Err(RuntimeError::Cancelled),result=tokio::time::timeout(Duration::from_secs(10),work)=>result.map_err(|_|RuntimeError::Network)?}
}
