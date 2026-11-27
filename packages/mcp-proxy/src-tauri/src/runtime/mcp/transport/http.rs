use super::*;
use crate::mcp::codec::{Document, Events};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{future::BoxFuture, stream::FuturesUnordered, FutureExt, StreamExt};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE},
    Client, Response,
};
use std::{path::Path, sync::Mutex};

pub(crate) fn encoded_name(value: &str) -> String {
    if value.is_empty()
        || (value.starts_with("=?base64?") && value.ends_with("?="))
        || value.trim() != value
        || value.bytes().any(|b| b != 9 && !(32..=126).contains(&b))
    {
        format!("=?base64?{}?=", STANDARD.encode(value.as_bytes()))
    } else {
        value.into()
    }
}

pub fn client(ca: Option<&Path>) -> Result<Client, RuntimeError> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10));
    if let Some(ca) = ca {
        let bytes = crate::files::read(ca, 1048576).map_err(|_| RuntimeError::Network)?;
        let certs =
            reqwest::Certificate::from_pem_bundle(&bytes).map_err(|_| RuntimeError::Network)?;
        if certs.is_empty() {
            return Err(RuntimeError::Network);
        }
        builder = builder.tls_certs_only(certs);
    }
    builder.build().map_err(|_| RuntimeError::Network)
}

#[derive(Clone)]
struct Http {
    client: Client,
    url: url::Url,
    endpoint: Arc<RwLock<url::Url>>,
    headers: HeaderMap,
    session: Arc<Mutex<Option<String>>>,
    version: Arc<RwLock<Option<String>>>,
    tool_headers: Arc<RwLock<HeaderMap>>,
    limit: usize,
    incoming: mpsc::Sender<Result<String, RuntimeError>>,
    ready: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
    acks: Arc<Acks>,
}
pub(super) async fn connect(config: &Value, limit: usize) -> Result<Transport, RuntimeError> {
    let url = url::Url::parse(config["url"].as_str().ok_or(RuntimeError::Network)?)
        .map_err(|_| RuntimeError::Network)?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err(RuntimeError::Network);
    }
    let mut headers = HeaderMap::new();
    if let Some(values) = config["headers"].as_object() {
        for (name, value) in values {
            headers.insert(
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| RuntimeError::Network)?,
                HeaderValue::from_str(value.as_str().ok_or(RuntimeError::Network)?)
                    .map_err(|_| RuntimeError::Network)?,
            );
        }
    }
    let (incoming, inbound) = mpsc::channel(128);
    let (send, mut outgoing) = mpsc::channel::<String>(128);
    let stop = CancellationToken::new();
    let task_stop = stop.clone();
    let version = Arc::new(RwLock::new(None));
    let tool_headers = Arc::new(RwLock::new(HeaderMap::new()));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let acks = Arc::new(Acks::default());
    let state = Http {
        client: client(None)?,
        endpoint: Arc::new(RwLock::new(url.clone())),
        url,
        headers,
        session: Arc::new(Mutex::new(None)),
        version: version.clone(),
        tool_headers: tool_headers.clone(),
        limit,
        incoming,
        ready: Arc::new(Mutex::new(Some(ready_tx))),
        acks: acks.clone(),
    };
    let legacy = config["transport"] == "sse";
    let task = tokio::spawn(async move {
        let mut jobs = FuturesUnordered::<BoxFuture<'static, Result<(), RuntimeError>>>::new();
        if legacy {
            jobs.push(get(state.clone(), true).boxed());
        }
        let mut listening = legacy;
        loop {
            tokio::select! {
                _=task_stop.cancelled()=>break,
                frame=outgoing.recv()=> {
                    let Some(frame)=frame else {break}; if frame.is_empty() {break;}
                    if jobs.len()>=128 {let _=state.incoming.send(Err(RuntimeError::Downstream)).await;break;}
                    jobs.push(post(state.clone(),frame).boxed());
                },
                result=jobs.next(), if !jobs.is_empty()=> {
                    if let Some(Err(error))=result {let _=state.incoming.send(Err(error)).await;break;}
                    if !listening && state.session.lock().unwrap().is_some() {
                        listening=true; jobs.push(get(state.clone(),false).boxed());
                    }
                }
            }
        }
        task_stop.cancel();
        Ok(())
    });
    let mut transport = Transport {
        inbound,
        send,
        stop,
        task: Some(task),
        failure: None,
        owner: None,
        acks,
        version,
        tool_headers,
    };
    if legacy
        && !matches!(
            tokio::time::timeout(Duration::from_secs(10), ready_rx).await,
            Ok(Ok(()))
        )
    {
        let _ = transport.close().await;
        return Err(RuntimeError::Network);
    }
    Ok(transport)
}
fn base(
    state: &Http,
    url: url::Url,
    method: reqwest::Method,
) -> Result<reqwest::RequestBuilder, RuntimeError> {
    let mut headers = state.headers.clone();
    for name in [
        "accept",
        "content-type",
        "mcp-session-id",
        "mcp-protocol-version",
        "mcp-method",
        "mcp-name",
        "last-event-id",
    ] {
        headers.remove(name);
    }
    if let Some(session) = state.session.lock().unwrap().as_ref() {
        headers.insert(
            "mcp-session-id",
            HeaderValue::from_str(session).map_err(|_| RuntimeError::Network)?,
        );
    }
    if let Some(version) = state.version.read().unwrap().as_ref() {
        headers.insert(
            "mcp-protocol-version",
            HeaderValue::from_str(version).map_err(|_| RuntimeError::Network)?,
        );
    }
    Ok(state.client.request(method, url).headers(headers))
}
async fn post(state: Http, frame: String) -> Result<(), RuntimeError> {
    let doc = Document::parse(&frame, state.limit)?;
    let receipt = Acks::key(&frame);
    let expected = doc.field("id");
    let probe = doc.text("method") == Some("server/discover");
    let endpoint = state.endpoint.read().unwrap().clone();
    let mut request = base(&state, endpoint, reqwest::Method::POST)?
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json, text/event-stream");
    if let Some(version) = doc
        .value()
        .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
        .and_then(Value::as_str)
    {
        let mut metadata = HeaderMap::new();
        metadata.insert(
            "mcp-protocol-version",
            HeaderValue::from_str(version).map_err(|_| RuntimeError::Network)?,
        );
        if let Some(method) = doc.text("method") {
            metadata.insert(
                "mcp-method",
                HeaderValue::from_str(method).map_err(|_| RuntimeError::Network)?,
            );
        }
        let params = Document::parse(
            &doc.field("params").unwrap_or_else(|| "{}".into()),
            state.limit,
        )?;
        if let Some(name) = params.header_text("name") {
            metadata.insert(
                "mcp-name",
                HeaderValue::from_str(&encoded_name(&name)).map_err(|_| RuntimeError::Network)?,
            );
        }
        request = request.headers(metadata);
        if doc.text("method") == Some("tools/call") {
            request = request.headers(state.tool_headers.read().unwrap().clone());
        }
    }
    let response = request.body(frame).send().await;
    let response = match response {
        Ok(response) => response,
        Err(_) => {
            state
                .acks
                .complete_key(&receipt, Err(RuntimeError::Network));
            return Err(RuntimeError::Network);
        }
    };
    let status = response.status();
    if !status.is_success() {
        state
            .acks
            .complete_key(&receipt, Err(RuntimeError::Network));
        if probe && status.is_client_error() && ![401, 403].contains(&status.as_u16()) {
            return Err(RuntimeError::UnsupportedProtocol);
        }
        return Err(RuntimeError::Network);
    }
    state.acks.complete_key(&receipt, Ok(()));
    if let Some(session) = response.headers().get("mcp-session-id") {
        let session = session.to_str().map_err(|_| RuntimeError::Downstream)?;
        let mut current = state.session.lock().unwrap();
        if current.as_ref().is_some_and(|s| s != session) {
            return Err(RuntimeError::Downstream);
        }
        *current = Some(session.into());
    }
    if status.as_u16() == 202 || status.as_u16() == 204 {
        return Ok(());
    }
    let end = consume(state.clone(), response, expected.as_deref(), false).await?;
    if expected.is_some() && !end.matched {
        let token = end
            .id
            .filter(|id| !id.is_empty())
            .ok_or(RuntimeError::Network)?;
        resume(state, expected.as_deref(), token, end.retry).await?;
    }
    Ok(())
}
struct StreamEnd {
    matched: bool,
    id: Option<String>,
    retry: Option<u64>,
}
async fn resume(
    state: Http,
    expected: Option<&str>,
    mut token: String,
    mut retry: Option<u64>,
) -> Result<(), RuntimeError> {
    let mut attempts = 0u32;
    loop {
        let delay = retry
            .unwrap_or(1000 * (3u64.pow(attempts)) / (2u64.pow(attempts)))
            .min(if retry.is_some() { u64::MAX } else { 30000 });
        tokio::time::sleep(Duration::from_millis(delay)).await;
        let mut request = base(&state, state.url.clone(), reqwest::Method::GET)?
            .header(ACCEPT, "text/event-stream");
        if !token.is_empty() {
            request = request.header("last-event-id", &token);
        }
        let response = match request.send().await {
            Ok(response) if response.status().is_success() => response,
            _ => {
                attempts += 1;
                if attempts >= 2 {
                    return Err(RuntimeError::Network);
                }
                continue;
            }
        };
        attempts = 0;
        let end = consume(state.clone(), response, expected, false).await?;
        if end.matched {
            return Ok(());
        }
        if let Some(id) = end.id {
            token = id;
        }
        if end.retry.is_some() {
            retry = end.retry;
        }
    }
}
async fn get(state: Http, legacy: bool) -> Result<(), RuntimeError> {
    let response = base(&state, state.url.clone(), reqwest::Method::GET)?
        .header(ACCEPT, "text/event-stream")
        .send()
        .await
        .map_err(|_| RuntimeError::Network)?;
    if !legacy && [404, 405].contains(&response.status().as_u16()) {
        return Ok(());
    }
    if !response.status().is_success() {
        return Err(RuntimeError::Network);
    }
    let end = consume(state.clone(), response, None, legacy).await?;
    if legacy {
        return Err(RuntimeError::Network);
    }
    resume(state, None, end.id.unwrap_or_default(), end.retry).await
}
async fn consume(
    state: Http,
    mut response: Response,
    expected: Option<&str>,
    legacy: bool,
) -> Result<StreamEnd, RuntimeError> {
    let sse = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|s| s.to_str().ok())
        .is_some_and(|s| s.split(';').next().unwrap_or("").trim() == "text/event-stream");
    let mut bytes = Vec::new();
    let mut events = Events::default();
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(_) if sse && events.last_id.as_ref().is_some_and(|id| !id.is_empty()) => {
                return Ok(StreamEnd {
                    matched: false,
                    id: events.last_id,
                    retry: events.retry,
                })
            }
            Err(_) => return Err(RuntimeError::Network),
        };
        if sse {
            for (event, data) in events.push(&chunk, state.limit)? {
                if legacy && event == "endpoint" {
                    let url = state.url.join(&data).map_err(|_| RuntimeError::Network)?;
                    if url.origin() != state.url.origin()
                        || !["http", "https"].contains(&url.scheme())
                    {
                        return Err(RuntimeError::Network);
                    }
                    *state.endpoint.write().unwrap() = url;
                    if let Some(ready) = state.ready.lock().unwrap().take() {
                        let _ = ready.send(());
                    }
                } else if event == "message"
                    && !data.is_empty()
                    && deliver(&state, &data, expected).await?
                {
                    return Ok(StreamEnd {
                        matched: true,
                        id: events.last_id,
                        retry: events.retry,
                    });
                }
            }
        } else {
            if bytes.len() + chunk.len() > state.limit {
                return Err(RuntimeError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
    }
    if !sse && !bytes.is_empty() {
        let matched = deliver(
            &state,
            std::str::from_utf8(&bytes).map_err(|_| RuntimeError::Downstream)?,
            expected,
        )
        .await?;
        return Ok(StreamEnd {
            matched,
            id: None,
            retry: None,
        });
    }
    Ok(StreamEnd {
        matched: false,
        id: events.last_id,
        retry: events.retry,
    })
}
async fn deliver(state: &Http, text: &str, expected: Option<&str>) -> Result<bool, RuntimeError> {
    let doc = Document::parse(text, state.limit)?;
    let frames = if doc.value().is_array() {
        doc.elements()
    } else {
        vec![doc.raw()]
    };
    let mut matched = false;
    for frame in frames {
        let doc = Document::parse(&frame, state.limit)?;
        matched |= expected.is_some()
            && doc.field("id").as_deref() == expected
            && (doc.field("result").is_some() || doc.field("error").is_some());
        state
            .incoming
            .send(Ok(frame))
            .await
            .map_err(|_| RuntimeError::Network)?;
    }
    Ok(matched)
}
