use crate::RuntimeError;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
pub mod http;
mod stdio;
type Receipt = oneshot::Receiver<Result<(), RuntimeError>>;
#[derive(Default)]
struct Acks {
    pending: Mutex<HashMap<String, oneshot::Sender<Result<(), RuntimeError>>>>,
}
struct AckGuard {
    acks: Arc<Acks>,
    key: String,
}
impl Drop for AckGuard {
    fn drop(&mut self) {
        self.acks.pending.lock().unwrap().remove(&self.key);
    }
}
impl Acks {
    fn key(raw: &str) -> String {
        format!("{:x}", Sha256::digest(raw.as_bytes()))
    }
    fn register(self: &Arc<Self>, raw: &str) -> Result<(AckGuard, Receipt), RuntimeError> {
        let key = Self::key(raw);
        let (tx, rx) = oneshot::channel();
        let mut pending = self.pending.lock().unwrap();
        if pending.len() >= 128 || pending.contains_key(&key) {
            return Err(RuntimeError::Unavailable);
        }
        pending.insert(key.clone(), tx);
        Ok((
            AckGuard {
                acks: self.clone(),
                key,
            },
            rx,
        ))
    }
    fn complete(&self, raw: &str, result: Result<(), RuntimeError>) {
        self.complete_key(&Self::key(raw), result);
    }
    fn complete_key(&self, key: &str, result: Result<(), RuntimeError>) {
        if let Some(tx) = self.pending.lock().unwrap().remove(key) {
            let _ = tx.send(result);
        }
    }
    fn cancel(&self) {
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(RuntimeError::Network));
        }
    }
}

pub struct Transport {
    pub inbound: mpsc::Receiver<Result<String, RuntimeError>>,
    pub send: mpsc::Sender<String>,
    stop: CancellationToken,
    task: Option<tokio::task::JoinHandle<Result<(), RuntimeError>>>,
    failure: Option<RuntimeError>,
    owner: Option<Arc<crate::process::SupervisorOwner>>,
    acks: Arc<Acks>,
    pub version: Arc<RwLock<Option<String>>>,
    pub tool_headers: Arc<RwLock<reqwest::header::HeaderMap>>,
}
impl Transport {
    pub async fn notify(&self, frame: String) -> Result<(), RuntimeError> {
        let (_guard, receipt) = self.acks.register(&frame)?;
        self.send
            .send(frame)
            .await
            .map_err(|_| RuntimeError::Network)?;
        tokio::select! {_=self.stop.cancelled()=>Err(RuntimeError::Network),result=receipt=>result.map_err(|_|RuntimeError::Network)?}
    }
    pub async fn connect(config: &Value, limit: usize) -> Result<Self, RuntimeError> {
        Self::connect_with_environment(config, limit, &environment(&[])).await
    }
    pub async fn connect_with_environment(
        config: &Value,
        limit: usize,
        env: &BTreeMap<String, String>,
    ) -> Result<Self, RuntimeError> {
        if config["transport"] == "stdio" {
            return stdio::connect(config, limit, env);
        }
        http::connect(config, limit).await
    }
    pub async fn close(&mut self) -> Result<(), RuntimeError> {
        self.inbound.close();
        self.acks.cancel();
        self.stop.cancel();
        let _ = self.send.try_send(String::new());
        if let Some(error) = self.failure {
            let Some(owner) = self.owner.clone() else {
                return Err(error);
            };
            tokio::task::spawn_blocking(move || owner.drain(Duration::ZERO))
                .await
                .map_err(|_| RuntimeError::Downstream)?
                .map_err(|_| RuntimeError::Downstream)?;
            self.failure = None;
        }
        if let Some(task) = self.task.as_mut() {
            let result = tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .map_err(|_| RuntimeError::Downstream)?;
            self.task.take();
            if let Err(error) = result.map_err(|_| RuntimeError::Downstream).and_then(|r| r) {
                self.failure = Some(error);
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn is_closed(&self) -> bool {
        self.stop.is_cancelled()
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        self.acks.cancel();
        self.stop.cancel();
        let _ = self.send.try_send(String::new());
    }
}

pub fn environment(excluded: &[String]) -> BTreeMap<String, String> {
    std::env::vars()
        .filter(|(name, _)| {
            let name = name.to_uppercase();
            !["KEY", "PASSWORD", "SECRET", "TOKEN"]
                .iter()
                .any(|word| name.contains(word))
                && !name.starts_with("DSH_")
                && !name.starts_with("MCP_PROXY_")
                && ![
                    "ELECTRON_RUN_AS_NODE",
                    "ELECTRON_LOG_FILE",
                    "CHROME_CRASHPAD_PIPE_NAME",
                    "CHROME_CRASHPAD_SERVER_URL",
                ]
                .contains(&name.as_str())
                && !excluded.iter().any(|key| key.eq_ignore_ascii_case(&name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn notifications_wait_for_http_acceptance_before_admission_continues() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicBool::new(false));
        let mark = accepted.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = [0; 4096];
            let _ = stream.read(&mut bytes).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            mark.store(true, Ordering::SeqCst);
            stream
                .write_all(
                    b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
        });
        let mut transport=Transport::connect(&serde_json::json!({"transport":"streamable-http","url":format!("http://{address}/mcp"),"headers":{}}),1048576).await.unwrap();
        transport
            .notify(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into())
            .await
            .unwrap();
        assert!(accepted.load(Ordering::SeqCst));
        transport.close().await.unwrap();
        server.await.unwrap();
    }
    #[tokio::test]
    async fn http_priming_stream_resumes_with_get_and_keeps_unicode_name_headers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for round in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0; 16384];
                let mut count = 0;
                while !bytes[..count].windows(4).any(|b| b == b"\r\n\r\n") {
                    count += stream.read(&mut bytes[count..]).await.unwrap();
                }
                let request = std::str::from_utf8(&bytes[..count]).unwrap();
                let body = if round == 0 {
                    assert!(request.starts_with("POST "));
                    assert!(request.contains("mcp-name: =?base64?5bel5YW3?="));
                    "id: fixture-token\nretry: 1\ndata:\n\n".to_owned()
                } else {
                    assert!(request.starts_with("GET "));
                    assert!(request.contains("last-event-id: fixture-token"));
                    "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"resultType\":\"complete\",\"content\":[]}}\n\n".to_owned()
                };
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            }
        });
        let config = serde_json::json!({"transport":"streamable-http","url":format!("http://{address}/mcp"),"headers":{}});
        let mut transport = Transport::connect(&config, 1048576).await.unwrap();
        transport.send.send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"工具","arguments":{},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#.into()).await.unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(3), transport.inbound.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(frame.contains("complete"));
        transport.close().await.unwrap();
        server.await.unwrap();
    }
    #[tokio::test]
    async fn native_http_derives_discovery_headers_and_reads_a_json_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0; 16384];
            let mut count = 0;
            while !bytes[..count].windows(4).any(|s| s == b"\r\n\r\n") {
                count += stream.read(&mut bytes[count..]).await.unwrap();
            }
            let request = std::str::from_utf8(&bytes[..count]).unwrap().to_lowercase();
            assert!(request.contains("mcp-method: server/discover"));
            assert!(request.contains("mcp-protocol-version: 2026-07-28"));
            let body = r#"{"jsonrpc":"2.0","id":0,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{}}}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        });
        let config = serde_json::json!({"transport":"streamable-http", "url":format!("http://{address}/mcp"),"headers":{}});
        let mut transport = Transport::connect(&config, 1048576).await.unwrap();
        transport.send.send(r#"{"jsonrpc":"2.0","id":0,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#.into()).await.unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(5), transport.inbound.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(frame.contains("supportedVersions"));
        transport.close().await.unwrap();
        server.await.unwrap();
    }
    #[tokio::test]
    async fn native_stdio_exchanges_discovery_and_joins_the_owned_process() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture", "transport":"stdio", "command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_| "node".into()), "args":[root.join("tests/local/fixtures/files.mjs")], "cwd":root, "env":{}});
        let mut transport = Transport::connect(&config, 1048576).await.unwrap();
        transport.send.send(r#"{"jsonrpc":"2.0","id":0,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"native-test","version":"1"},"io.modelcontextprotocol/clientCapabilities":{"roots":{}}}}}"#.into()).await.unwrap();
        let text =
            tokio::time::timeout(std::time::Duration::from_secs(10), transport.inbound.recv())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        let response: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(response["id"], 0);
        assert!(response["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "2026-07-28"));
        transport.close().await.unwrap();
    }
}
