use super::{codec::Document, transport::Transport};
use crate::RuntimeError;
use futures_util::{
    future::{BoxFuture, Shared},
    stream::FuturesUnordered,
    FutureExt, StreamExt,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct Limits {
    pub frame: usize,
    pub pages: usize,
    pub callbacks: usize,
    pub records: usize,
    pub startup_ms: u64,
    pub call_ms: u64,
    pub cancel_ms: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            frame: 1048576,
            pages: 64,
            callbacks: 32,
            records: 4096,
            startup_ms: 10000,
            call_ms: 60000,
            cancel_ms: 5000,
        }
    }
}
#[derive(Clone)]
pub struct Callback {
    pub method: String,
    pub params: String,
    pub stop: CancellationToken,
}
pub type Handler =
    Arc<dyn Fn(Callback) -> BoxFuture<'static, Result<String, RuntimeError>> + Send + Sync>;
#[derive(Clone)]
pub struct Tool {
    pub descriptor: String,
    pub name: String,
}
const MODERN: &str = "2026-07-28";
const LEGACY: &[&str] = &[
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];
type Response = Shared<BoxFuture<'static, Result<String, RuntimeError>>>;
type CallbackJob = BoxFuture<'static, (u64, String, Result<String, RuntimeError>)>;
#[derive(Clone)]
struct Record {
    method: String,
    stop: CancellationToken,
    response: Response,
}
#[derive(Clone)]
struct Context {
    parent: u64,
    handler: Handler,
    stop: CancellationToken,
    requests: Arc<AtomicUsize>,
}
pub struct Client {
    pub tools: Vec<Tool>,
    pub info: Option<String>,
    pub instructions: Option<String>,
    transport: Transport,
    config: Value,
    limits: Limits,
    modern: bool,
    sequence: u64,
    parent: u64,
    // The transport may have delivered this invocation once it accepts the first tools/call.
    call_dispatched: bool,
    live: bool,
    closing: bool,
    records: HashMap<(u64, String), Record>,
    callback_jobs: FuturesUnordered<CallbackJob>,
    callback_queued: HashSet<(u64, String)>,
    task: Option<String>,
}
impl Client {
    pub async fn open(
        config: &Value,
        limits: Limits,
        excluded: &[String],
    ) -> Result<Self, RuntimeError> {
        Self::open_cancellable(config, limits, excluded, CancellationToken::new()).await
    }
    pub async fn open_cancellable(
        config: &Value,
        limits: Limits,
        excluded: &[String],
        stop: CancellationToken,
    ) -> Result<Self, RuntimeError> {
        let mut client = None;
        Self::open_into(&mut client, config, limits, excluded, stop).await?;
        client.ok_or(RuntimeError::Unavailable)
    }
    /// Keep the original client in its slot until its owned transport has closed.
    pub(super) async fn open_into<'a>(
        slot: &'a mut Option<Self>,
        config: &Value,
        limits: Limits,
        excluded: &[String],
        stop: CancellationToken,
    ) -> Result<&'a Self, RuntimeError> {
        if let Some(previous) = slot.as_mut() {
            previous.close().await?;
            *slot = None;
        }
        if stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let deadline = Instant::now() + Duration::from_millis(limits.startup_ms);
        let environment = super::transport::environment(excluded);
        let transport =
            Transport::connect_with_environment(config, limits.frame, &environment).await?;
        let client = slot.insert(Self {
            tools: Vec::new(),
            info: None,
            instructions: None,
            transport,
            config: config.clone(),
            limits,
            modern: config["transport"] != "sse",
            sequence: 0,
            parent: 0,
            call_dispatched: false,
            live: true,
            closing: false,
            records: HashMap::new(),
            callback_jobs: FuturesUnordered::new(),
            callback_queued: HashSet::new(),
            task: None,
        });
        let result = client.admit(&environment, &stop, deadline).await;
        if let Err(error) = result {
            client.close().await?;
            *slot = None;
            return Err(error);
        }
        Ok(slot.as_ref().expect("admitted client"))
    }
    async fn admit(
        &mut self,
        environment: &std::collections::BTreeMap<String, String>,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<(), RuntimeError> {
        if self.modern {
            match self
                .rpc("server/discover", "{}", None, stop, deadline)
                .await
            {
                Ok(discovery) => {
                    if discovery.text("resultType") != Some("complete")
                        || !discovery.value()["supportedVersions"]
                            .as_array()
                            .is_some_and(|versions| versions.iter().any(|v| v == MODERN))
                    {
                        return Err(RuntimeError::UnsupportedProtocol);
                    }
                    *self.transport.version.write().unwrap() = Some(MODERN.into());
                    self.instructions = discovery.field("instructions");
                    self.info = discovery
                        .value()
                        .get("_meta")
                        .map(|_| {
                            Document::parse(&discovery.field("_meta").unwrap(), self.limits.frame)
                        })
                        .transpose()?
                        .and_then(|meta| meta.field("io.modelcontextprotocol/serverInfo"));
                }
                Err(RuntimeError::UnsupportedProtocol) => {
                    self.transport.close().await?;
                    self.transport = Transport::connect_with_environment(
                        &self.config,
                        self.limits.frame,
                        environment,
                    )
                    .await?;
                    self.modern = false;
                }
                Err(error) => return Err(error),
            }
        }
        if !self.modern {
            let params=serde_json::json!({"protocolVersion":LEGACY[0],"clientInfo":{"name":"dsh-mcp-proxy","version":env!("CARGO_PKG_VERSION")},"capabilities":capabilities()}).to_string();
            let initialized = self
                .rpc("initialize", &params, None, stop, deadline)
                .await?;
            let version = initialized
                .text("protocolVersion")
                .filter(|v| LEGACY.contains(v))
                .ok_or(RuntimeError::UnsupportedProtocol)?;
            *self.transport.version.write().unwrap() = Some(version.into());
            self.instructions = initialized.field("instructions");
            self.info = initialized.field("serverInfo");
            tokio::time::timeout(
                Duration::from_millis(self.limits.startup_ms),
                self.transport
                    .notify(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into()),
            )
            .await
            .map_err(|_| RuntimeError::Downstream)??;
            if initialized.value().pointer("/capabilities/tools").is_none() {
                return Ok(());
            }
        }
        self.discover(stop, deadline).await
    }
    async fn discover(
        &mut self,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<(), RuntimeError> {
        let mut cursor = None;
        let mut cursors = HashSet::new();
        let mut names = HashSet::new();
        let mut tools = Vec::new();
        for _ in 0..self.limits.pages {
            let params = cursor
                .as_ref()
                .map(|cursor| format!("{{\"cursor\":{cursor}}}"))
                .unwrap_or_else(|| "{}".into());
            let page = self
                .operation("tools/list", &params, None, stop, deadline)
                .await?;
            if self.modern
                && (page.value()["ttlMs"].as_u64().is_none()
                    || !page
                        .text("cacheScope")
                        .is_some_and(|v| ["public", "private"].contains(&v)))
            {
                return Err(RuntimeError::Downstream);
            }
            let entries = Document::parse(
                &page.field("tools").ok_or(RuntimeError::Downstream)?,
                self.limits.frame,
            )?;
            if !entries.value().is_array() {
                return Err(RuntimeError::Downstream);
            }
            for raw in entries.elements() {
                let tool = Document::parse(&raw, self.limits.frame)?;
                if !tool.value()["name"].is_string()
                    || tool.value()["name"] == ""
                    || !tool.value()["inputSchema"].is_object()
                {
                    return Err(RuntimeError::Downstream);
                }
                let name = tool.field("name").ok_or(RuntimeError::Downstream)?;
                if !names.insert(name.clone()) {
                    return Err(RuntimeError::Downstream);
                }
                tools.push(Tool {
                    descriptor: raw,
                    name,
                });
            }
            cursor = page.field("nextCursor");
            if cursor.is_none() {
                self.tools = tools;
                return Ok(());
            }
            if !page.value()["nextCursor"].is_string() || !cursors.insert(cursor.clone().unwrap()) {
                return Err(RuntimeError::Downstream);
            }
        }
        Err(RuntimeError::Downstream)
    }
    pub fn connected(&self) -> bool {
        self.live && !self.transport.is_closed()
    }
    fn deadline_error(&self) -> RuntimeError {
        if self.call_dispatched {
            RuntimeError::Unknown
        } else {
            RuntimeError::Downstream
        }
    }
    pub async fn call(
        &mut self,
        name: &str,
        args: &str,
        handler: Handler,
        stop: CancellationToken,
    ) -> Result<String, RuntimeError> {
        self.call_dispatched = false;
        if !self.live || stop.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .ok_or(RuntimeError::Downstream)?
            .descriptor
            .clone();
        let tool = Document::parse(&tool, self.limits.frame)?;
        *self.transport.tool_headers.write().unwrap() = if self.modern {
            super::headers::mirrored(&tool, &Document::parse(args, self.limits.frame)?)
        } else {
            reqwest::header::HeaderMap::new()
        };
        // Modern SDK admission compiles this before any tool can have side effects.
        let output = if self.modern {
            tool.value()
                .get("outputSchema")
                .map(jsonschema::validator_for)
                .transpose()
                .map_err(|_| RuntimeError::Downstream)?
        } else {
            None
        };
        let context = Context {
            parent: self.parent,
            handler,
            stop: stop.child_token(),
            requests: Arc::new(AtomicUsize::new(0)),
        };
        self.parent += 1;
        self.task = None;
        let deadline = Instant::now() + Duration::from_millis(self.limits.call_ms);
        let required = !self.modern
            && tool
                .value()
                .pointer("/execution/taskSupport")
                .and_then(Value::as_str)
                == Some("required");
        let params = format!(
            "{{\"name\":{name},\"arguments\":{args}{}}}",
            if required { ",\"task\":{}" } else { "" }
        );
        let mut result = self
            .operation("tools/call", &params, Some(&context), &stop, deadline)
            .await;
        if result
            .as_ref()
            .is_ok_and(|result| result.field("task").is_some())
        {
            if self.modern {
                result = Err(RuntimeError::Downstream);
            } else {
                let task = result
                    .as_ref()
                    .unwrap()
                    .value()
                    .pointer("/task/taskId")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let Some(task) = task {
                    self.task = Some(task);
                    result = self.finish_task(&context, &stop, deadline).await;
                } else {
                    result = Err(RuntimeError::Downstream);
                }
            }
        }
        let result = result.and_then(|result| {
            if !result.value()["content"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_object))
            {
                return Err(RuntimeError::Downstream);
            }
            if result.value()["isError"] != true {
                if let Some(schema) = tool.value().get("outputSchema") {
                    let structured = result
                        .value()
                        .get("structuredContent")
                        .ok_or(RuntimeError::Downstream)?;
                    let legacy;
                    let validator = if let Some(output) = output.as_ref() {
                        output
                    } else {
                        legacy = jsonschema::validator_for(schema)
                            .map_err(|_| RuntimeError::Downstream)?;
                        &legacy
                    };
                    if !validator.is_valid(structured) {
                        return Err(RuntimeError::Downstream);
                    }
                }
            }
            Ok(result.raw())
        });
        context.stop.cancel();
        if let Err(operation_error) = &result {
            self.close().await.map_err(|cleanup_error| {
                if *operation_error == RuntimeError::Unknown {
                    RuntimeError::Unknown
                } else {
                    cleanup_error
                }
            })?;
        } else {
            let cleanup = CancellationToken::new();
            let deadline = Instant::now() + Duration::from_millis(self.limits.cancel_ms);
            while !self.callback_jobs.is_empty() {
                let done = tokio::time::timeout_at(deadline, self.callback_jobs.next())
                    .await
                    .map_err(|_| self.deadline_error())?;
                if let Some((parent, id, result)) = done {
                    self.callback_queued.remove(&(parent, id.clone()));
                    self.send_frame(callback_reply(&id, result), &cleanup, deadline)
                        .await?;
                }
            }
        }
        self.task = None;
        result
    }
    async fn finish_task(
        &mut self,
        context: &Context,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<Document, RuntimeError> {
        let params =
            serde_json::json!({"taskId":self.task.as_ref().ok_or(RuntimeError::Downstream)?})
                .to_string();
        loop {
            let status = self
                .rpc("tasks/get", &params, Some(context), stop, deadline)
                .await?;
            if status.text("taskId") != self.task.as_deref() {
                return Err(RuntimeError::Downstream);
            }
            match status.text("status") {
                Some("completed" | "failed" | "cancelled" | "input_required") => {
                    return self
                        .rpc("tasks/result", &params, Some(context), stop, deadline)
                        .await
                }
                Some("working") => {}
                _ => return Err(RuntimeError::Downstream),
            }
            let wait = status.value()["pollInterval"]
                .as_u64()
                .unwrap_or(100)
                .clamp(1, 1000);
            tokio::select! {_=stop.cancelled()=>return Err(RuntimeError::Cancelled),_=tokio::time::sleep_until(deadline)=>return Err(self.deadline_error()),_=tokio::time::sleep(Duration::from_millis(wait))=>{}}
        }
    }
    async fn operation(
        &mut self,
        method: &str,
        original: &str,
        context: Option<&Context>,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<Document, RuntimeError> {
        let mut params = original.to_owned();
        for _ in 0..=self.limits.callbacks {
            let result = self.rpc(method, &params, context, stop, deadline).await?;
            if !self.modern {
                return Ok(result);
            }
            match result.text("resultType") {
                Some("complete") => return Ok(result),
                Some("input_required") => {}
                _ => return Err(RuntimeError::Downstream),
            }
            let requests = result.field("inputRequests").unwrap_or_else(|| "{}".into());
            let requests = Document::parse(&requests, self.limits.frame)?;
            if !requests.value().is_object() {
                return Err(RuntimeError::Downstream);
            }
            if requests.properties().is_empty() && !result.value()["requestState"].is_string() {
                return Err(RuntimeError::Downstream);
            }
            let round = stop.child_token();
            let mut jobs = FuturesUnordered::new();
            for (key, request) in requests.properties() {
                let request = Document::parse(&request, self.limits.frame)?;
                let method = request
                    .text("method")
                    .ok_or(RuntimeError::Downstream)?
                    .to_owned();
                let params = request.field("params").unwrap_or_else(|| "{}".into());
                let work = self.callback(&method, &params, context, round.child_token())?;
                jobs.push(async move { (key, work.await) });
            }
            let mut responses = Vec::new();
            let mut failed = None;
            while !jobs.is_empty() {
                let done = tokio::select! {
                    _=stop.cancelled()=>{round.cancel();failed.get_or_insert(RuntimeError::Cancelled);jobs.next().await},
                    _=tokio::time::sleep_until(deadline)=>{round.cancel();failed.get_or_insert(self.deadline_error());jobs.next().await},
                    done=jobs.next()=>done,
                };
                let Some((key, result)) = done else { break };
                match result {
                    Ok(result) => responses.push(format!("{key}:{result}")),
                    Err(error) => {
                        round.cancel();
                        failed.get_or_insert(error);
                    }
                }
            }
            if let Some(error) = failed {
                return Err(error);
            }
            let mut next = Document::parse(original, self.limits.frame)?;
            next = next.set("inputResponses", &format!("{{{}}}", responses.join(",")))?;
            if let Some(state) = result.field("requestState") {
                if !result.value()["requestState"].is_string() {
                    return Err(RuntimeError::Downstream);
                }
                next = next.set("requestState", &state)?;
            }
            params = next.raw();
            if requests.properties().is_empty() {
                tokio::select! {_=stop.cancelled()=>return Err(RuntimeError::Cancelled),_=tokio::time::sleep_until(deadline)=>return Err(self.deadline_error()),_=tokio::time::sleep(Duration::from_millis(250))=>{}}
            }
        }
        Err(RuntimeError::Downstream)
    }
    fn roots(&self) -> Result<String, RuntimeError> {
        let roots = self.config["roots"]
            .as_array()
            .map(|roots| {
                roots
                    .iter()
                    .map(|root| {
                        let url = url::Url::from_file_path(
                            root.as_str().ok_or(RuntimeError::Downstream)?,
                        )
                        .map_err(|_| RuntimeError::Downstream)?;
                        Ok(serde_json::json!({"uri":url.as_str()}))
                    })
                    .collect::<Result<Vec<_>, RuntimeError>>()
            })
            .transpose()?
            .unwrap_or_default();
        Ok(serde_json::json!({"roots":roots}).to_string())
    }
    fn callback(
        &self,
        method: &str,
        params: &str,
        context: Option<&Context>,
        stop: CancellationToken,
    ) -> Result<BoxFuture<'static, Result<String, RuntimeError>>, RuntimeError> {
        if method == "roots/list" {
            let roots = self.roots()?;
            return Ok(async move { Ok(roots) }.boxed());
        }
        let kind = match method {
            "sampling/createMessage" => "sampling",
            "elicitation/create" => "elicitation",
            _ => return Err(RuntimeError::Downstream),
        };
        let context = context.ok_or(RuntimeError::Downstream)?.clone();
        if context.stop.is_cancelled()
            || context.requests.fetch_add(1, Ordering::SeqCst) >= self.limits.callbacks
        {
            return Err(RuntimeError::Downstream);
        }
        let params = Document::parse(params, self.limits.frame)?;
        if !params.value().is_object() {
            return Err(RuntimeError::Downstream);
        }
        if kind == "sampling"
            && (!params.value()["messages"].is_array() || !params.value()["maxTokens"].is_i64())
        {
            return Err(RuntimeError::Downstream);
        }
        if kind == "elicitation" && !params.value()["message"].is_string() {
            return Err(RuntimeError::Downstream);
        }
        let callback = Callback {
            method: kind.into(),
            params: params.raw(),
            stop: stop.clone(),
        };
        let limit = self.limits.frame;
        Ok(async move{
            let raw=tokio::select!{_=stop.cancelled()=>return Err(RuntimeError::Cancelled),_=context.stop.cancelled()=>return Err(RuntimeError::Cancelled),result=(context.handler)(callback)=>result?};
            let response=Document::parse(&raw,limit)?;
            let valid=if kind=="sampling"{response.text("role").is_some_and(|r|["user","assistant"].contains(&r))&&response.value()["model"].is_string()&&(response.value()["content"].is_object()||response.value()["content"].is_array())}else{
                response.text("action").is_some_and(|a|["accept","decline","cancel"].contains(&a))&&response.value().get("content").is_none_or(|c|c.as_object().is_some_and(|c|c.values().all(|v|v.is_string()||v.is_boolean()||v.is_number()||v.as_array().is_some_and(|a|a.iter().all(Value::is_string)))))
            };
            if !valid{return Err(RuntimeError::Downstream);}Ok(response.raw())
        }.boxed())
    }
    async fn rpc(
        &mut self,
        method: &str,
        params: &str,
        context: Option<&Context>,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<Document, RuntimeError> {
        self.sequence += 1;
        let id = self.sequence.to_string();
        let mut params = Document::parse(params, self.limits.frame)?;
        if self.modern {
            params=params.set("_meta",&serde_json::json!({"io.modelcontextprotocol/protocolVersion":MODERN,"io.modelcontextprotocol/clientInfo":{"name":"dsh-mcp-proxy","version":env!("CARGO_PKG_VERSION")},"io.modelcontextprotocol/clientCapabilities":capabilities()}).to_string())?;
        }
        let frame = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":{},\"params\":{}}}",
            serde_json::to_string(method).map_err(|_| RuntimeError::Downstream)?,
            params.raw()
        );
        self.send_frame(frame, stop, deadline).await?;
        if method == "tools/call" {
            self.call_dispatched = true;
        }
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>{
                    let frame=format!("{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{{\"requestId\":{id}}}}}");let _=self.transport.send.try_send(frame);return Err(RuntimeError::Cancelled);
                },
                _=tokio::time::sleep_until(deadline)=>return Err(self.deadline_error()),
                done=self.callback_jobs.next(),if !self.callback_jobs.is_empty()=>{
                    if let Some((parent,id,result))=done{
                        self.callback_queued.remove(&(parent,id.clone()));
                        self.send_frame(callback_reply(&id,result),stop,deadline).await?;
                    }
                },
                next=self.transport.inbound.recv()=>{
                    let raw=next.ok_or(RuntimeError::Network)??;let message=Document::parse(&raw,self.limits.frame)?;
                    if message.text("jsonrpc")!=Some("2.0"){return Err(RuntimeError::Downstream);}
                    if let Some(method)=message.text("method"){
                        if self.modern{continue;}
                        if self.closing{if let Some(id)=message.field("id"){self.send_frame(callback_reply(&id,Err(RuntimeError::Cancelled)),stop,deadline).await?;}continue;}
                        if method=="notifications/cancelled"{
                            let params=Document::parse(&message.field("params").unwrap_or_else(||"{}".into()),self.limits.frame)?;
                            if let Some(id)=params.field("requestId"){for ((_,record_id),record) in &self.records{if *record_id==id{record.stop.cancel();}}}continue;
                        }
                        let Some(callback_id)=message.field("id")else{continue;};
                        let params=message.field("params").unwrap_or_else(||"{}".into());
                        let task=Document::parse(&params,self.limits.frame)?;
                        let related=task.value().pointer("/_meta/io.modelcontextprotocol~1related-task/taskId").and_then(Value::as_str);
                        let valid_task=method=="roots/list"||related==self.task.as_deref();
                        let parent=context.map(|c|c.parent).unwrap_or(u64::MAX);
                        let key=(parent,callback_id.clone());
                        if self.callback_queued.contains(&key){continue;}
                        let response=if let Some(record)=self.records.get(&key){
                            if record.method!=method{return Err(RuntimeError::Downstream);}record.response.clone()
                        }else{
                            if self.records.len()>=self.limits.records{return Err(RuntimeError::Downstream);}
                            let token=context.map(|c|c.stop.child_token()).unwrap_or_default();
                            let response=if valid_task{self.callback(method,&params,context,token.clone())}else{Err(RuntimeError::Downstream)};
                            let response=match response{Ok(response)=>response,Err(error)=>async move{Err(error)}.boxed()}.shared();
                            self.records.insert(key.clone(),Record{method:method.into(),stop:token,response:response.clone()});response
                        };
                        self.callback_queued.insert(key);
                        self.callback_jobs.push(async move{(parent,callback_id,response.await)}.boxed());
                    }else if message.field("id").as_deref()==Some(&id){
                        if let Some(error)=message.value().get("error"){
                            return Err(if error["code"].as_i64()==Some(-32601){RuntimeError::UnsupportedProtocol}else{RuntimeError::Downstream});
                        }
                        let result=Document::parse(&message.field("result").ok_or(RuntimeError::Downstream)?,self.limits.frame)?;
                        // Synchronous capture precedes any following callback in the inbound queue.
                        if method=="tools/call" && !self.modern {if let Some(task)=result.value().pointer("/task/taskId").and_then(Value::as_str){self.task=Some(task.into());}}
                        return Ok(result);
                    }
                }
            }
        }
    }
    async fn send_frame(
        &mut self,
        frame: String,
        stop: &CancellationToken,
        deadline: Instant,
    ) -> Result<(), RuntimeError> {
        if frame.len() > self.limits.frame {
            return Err(RuntimeError::TooLarge);
        }
        if Instant::now() >= deadline {
            return Err(self.deadline_error());
        }
        tokio::select! {biased; _=stop.cancelled()=>Err(RuntimeError::Cancelled),_=tokio::time::sleep_until(deadline)=>Err(self.deadline_error()),result=self.transport.send.send(frame)=>result.map_err(|_|RuntimeError::Network)}
    }
    pub async fn close(&mut self) -> Result<(), RuntimeError> {
        self.live = false;
        for record in self.records.values() {
            record.stop.cancel();
        }
        if !self.closing {
            self.closing = true;
            if let Some(task) = self.task.take() {
                let params = serde_json::json!({"taskId":task}).to_string();
                let cleanup = CancellationToken::new();
                let _ = self
                    .rpc(
                        "tasks/cancel",
                        &params,
                        None,
                        &cleanup,
                        Instant::now() + Duration::from_millis(self.limits.cancel_ms),
                    )
                    .await;
            }
        }
        self.records.clear();
        self.callback_jobs.clear();
        self.callback_queued.clear();
        self.transport.close().await
    }
}
fn capabilities() -> Value {
    serde_json::json!({"roots":{},"sampling":{},"elicitation":{"form":{},"url":{}}})
}
fn callback_reply(id: &str, result: Result<String, RuntimeError>) -> String {
    match result{
        Ok(result)=>format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}"),
        Err(error)=>format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":{},\"message\":\"Local callback failed\"}}}}",if error==RuntimeError::Cancelled{-32800}else{-32603}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    #[tokio::test]
    async fn legacy_callback_numeric_zero_cancellation_is_observed() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/utils/native-mcp/task-callback.mjs")],"cwd":root,"roots":[root],"env":{"NATIVE_FIXTURE_CANCEL_ZERO":"1"}});
        let mut client = Client::open(
            &config,
            Limits {
                call_ms: 1500,
                ..Limits::default()
            },
            &[],
        )
        .await
        .unwrap();
        let handler: Handler = Arc::new(|_| std::future::pending().boxed());
        let result = client
            .call("\"pending\"", "{}", handler, CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("numeric-zero-cancelled"));
        client.close().await.unwrap();
    }
    #[tokio::test]
    async fn configured_http_interop_fixture() {
        let Ok(url) = std::env::var("MCP_PROXY_NATIVE_HTTP_URL") else {
            return;
        };
        assert_eq!(url::Url::parse(&url).unwrap().host_str(), Some("127.0.0.1"));
        let mode = std::env::var("MCP_PROXY_NATIVE_HTTP_MODE").unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":std::env::var("MCP_PROXY_NATIVE_HTTP_TRANSPORT").unwrap(),"url":url,"headers":{},"cwd":root,"roots":[root]});
        let mut client = Client::open(&config, Limits::default(), &[]).await.unwrap();
        let handler: Handler = Arc::new(|callback| {
            async move{
            match callback.method.as_str(){"sampling"=>Ok(r#"{"role":"assistant","content":{"type":"text","text":"native answer"},"model":"fixture"}"#.into()),"elicitation"=>Ok(r#"{"action":"accept","content":{"name":"native answer"}}"#.into()),_=>Err(RuntimeError::Downstream)}
        }.boxed()
        });
        if mode == "modern" {
            let result = client
                .call("\"interactive\"", "{}", handler, CancellationToken::new())
                .await
                .unwrap();
            let result = Document::parse(&result, 1048576).unwrap();
            assert_eq!(
                result.value()["structuredContent"]["sampling"]["model"],
                "fixture"
            );
            assert_eq!(
                result.value()["structuredContent"]["elicitation"]["content"]["name"],
                "native answer"
            );
            assert!(
                result.value()["structuredContent"]["roots"]["roots"][0]["uri"]
                    .as_str()
                    .unwrap()
                    .starts_with("file:")
            );
        } else if mode == "header-mismatch" {
            assert!(client
                .call(
                    "\"mirrored\"",
                    r#"{"tenant":" 中 "}"#,
                    handler,
                    CancellationToken::new()
                )
                .await
                .is_err());
        } else if mode == "legacy" {
            let result = client
                .call("\"ping\"", "{}", handler.clone(), CancellationToken::new())
                .await
                .unwrap();
            assert!(result.contains("pong"));
            let result = client
                .call(
                    "\"sample\"",
                    "{}",
                    handler.clone(),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert!(result.contains("native answer"));
            let result = client
                .call("\"ask\"", "{}", handler, CancellationToken::new())
                .await
                .unwrap();
            assert!(result.contains("native answer"));
        } else if mode == "abort-task" {
            assert!(tokio::time::timeout(
                Duration::from_millis(200),
                client.call("\"task\"", "{}", handler, CancellationToken::new())
            )
            .await
            .is_err());
            assert!(client.task.is_some());
        } else {
            let result = client
                .call("\"task\"", "{}", handler, CancellationToken::new())
                .await;
            if ["foreign-task", "bad-output"].contains(&mode.as_str()) {
                assert!(result.is_err());
            } else {
                assert!(result.unwrap().contains("content"));
            }
        }
        client.close().await.unwrap();
    }
    #[tokio::test]
    async fn legacy_callback_continues_polling_across_task_status_responses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/utils/native-mcp/task-callback.mjs")],"cwd":root,"roots":[root],"env":{}});
        let mut client = Client::open(
            &config,
            Limits {
                call_ms: 1500,
                ..Limits::default()
            },
            &[],
        )
        .await
        .unwrap();
        let handler: Handler = Arc::new(|_| {
            async{tokio::time::sleep(Duration::from_millis(70)).await;Ok(r#"{"role":"assistant","content":{"type":"text","text":"fixture"},"model":"fixture"}"#.into())}.boxed()
        });
        let result = client
            .call("\"pending\"", "{}", handler, CancellationToken::new())
            .await
            .unwrap();
        assert!(result.contains("callback-completed"));
        client.close().await.unwrap();
    }
    #[tokio::test]
    async fn local_timeout_after_tool_dispatch_has_an_unknown_outcome() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let marker = fixture.path().join("written.txt");
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":root,"roots":[root],"env":{}});
        let mut client = Client::open(
            &config,
            Limits {
                call_ms: 600,
                ..Limits::default()
            },
            &[],
        )
        .await
        .unwrap();
        let args =
            serde_json::json!({"path":marker,"text":"once","release":fixture.path().join("hold")})
                .to_string();
        let params = format!(r#"{{"name":"append-wait","arguments":{args}}}"#);
        let expired = client
            .rpc(
                "tools/call",
                &params,
                None,
                &CancellationToken::new(),
                Instant::now(),
            )
            .await;
        assert_eq!(expired.err(), Some(RuntimeError::Downstream));
        assert!(!marker.exists());
        let handler: Handler = Arc::new(|_| async { Err(RuntimeError::Downstream) }.boxed());
        let result = {
            let call = client.call("\"append-wait\"", &args, handler, CancellationToken::new());
            tokio::pin!(call);
            assert!(futures_util::poll!(&mut call).is_pending());
            // Drive the transport independently until the tool's write is visible, then
            // resume polling the call so the deadline cannot kill a half-written fixture.
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    match std::fs::read_to_string(&marker) {
                        Ok(text) if !text.is_empty() => {
                            assert_eq!(text, "once");
                            break;
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => panic!("Cannot read test marker: {e}"),
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("fixture did not finish the write");
            call.await
        };
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "once");
        assert_eq!(result.unwrap_err(), RuntimeError::Unknown);
        assert!(!client.connected());
    }

    #[tokio::test]
    async fn modern_callback_timeout_cancels_and_retires_the_driver() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":root,"roots":[root],"env":{}});
        let limits = Limits {
            call_ms: 200,
            ..Limits::default()
        };
        let mut client = Client::open(&config, limits, &[]).await.unwrap();
        let handler: Handler = Arc::new(|_| std::future::pending().boxed());
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            client.call("\"sample\"", "{}", handler, CancellationToken::new()),
        )
        .await;
        assert!(matches!(result, Ok(Err(RuntimeError::Unknown))));
        assert!(!client.connected());
    }
    #[tokio::test]
    async fn modern_stdio_discovers_calls_and_keeps_one_callback_owner() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":root,"roots":[root],"env":{}});
        let mut client = Client::open(&config, Limits::default(), &[]).await.unwrap();
        assert!(client.tools.iter().any(|tool| tool.name == "\"pid\""));
        let handler: Handler = Arc::new(|callback| {
            async move{
            match callback.method.as_str(){
                "sampling"=>Ok(r#"{"role":"assistant","content":{"type":"text","text":"native answer"},"model":"fixture"}"#.into()),
                "elicitation"=>Ok(r#"{"action":"accept","content":{"name":"native answer"}}"#.into()),
                _=>Err(RuntimeError::Downstream)
            }
        }.boxed()
        });
        let result = client
            .call("\"pid\"", "{}", handler.clone(), CancellationToken::new())
            .await
            .unwrap();
        let result = Document::parse(&result, 1048576).unwrap();
        assert!(result.value()["structuredContent"]["pid"].as_u64().unwrap() > 0);
        let sample = client
            .call(
                "\"sample\"",
                "{}",
                handler.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let sample = Document::parse(&sample, 1048576).unwrap();
        assert_eq!(
            sample.value()["structuredContent"]["sample"]["model"],
            "fixture"
        );
        let ask = client
            .call("\"ask\"", "{}", handler, CancellationToken::new())
            .await
            .unwrap();
        let ask = Document::parse(&ask, 1048576).unwrap();
        assert_eq!(
            ask.value()["structuredContent"]["answer"]["content"]["name"],
            "native answer"
        );
        client.close().await.unwrap();
    }
    #[tokio::test]
    async fn modern_invalid_output_schema_is_rejected_before_tool_side_effects() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/files.mjs")],"cwd":fixture.path(),"roots":[fixture.path()],"env":{}});
        let mut client = Client::open(&config, Limits::default(), &[]).await.unwrap();
        let tool = client
            .tools
            .iter_mut()
            .find(|tool| tool.name == "\"append\"")
            .unwrap();
        let mut descriptor: Value = serde_json::from_str(&tool.descriptor).unwrap();
        descriptor["outputSchema"] = serde_json::json!({"type":"invalid-schema-type"});
        tool.descriptor = descriptor.to_string();
        let output = fixture.path().join("must-not-be-written.txt");
        let args = serde_json::json!({"path":output,"text":"unexpected side effect"}).to_string();
        let handler: Handler = Arc::new(|_| async { Err(RuntimeError::Downstream) }.boxed());
        assert!(client
            .call("\"append\"", &args, handler, CancellationToken::new())
            .await
            .is_err());
        assert!(!output.exists());
        assert!(client.connected());
        client.close().await.unwrap();
    }
    #[tokio::test]
    async fn legacy_stdio_task_submits_the_tool_exactly_once() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let config = serde_json::json!({"service":"fixture","transport":"stdio","command":std::env::var("MCP_PROXY_TEST_NODE").unwrap_or_else(|_|"node".into()),"args":[root.join("tests/local/fixtures/task-stdio.mjs")],"cwd":fixture.path(),"roots":[fixture.path()],"env":{}});
        let mut client = Client::open(&config, Limits::default(), &[]).await.unwrap();
        let handler: Handler = Arc::new(|_| async { Err(RuntimeError::Downstream) }.boxed());
        let result = client
            .call("\"write-task\"", "{}", handler, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            Document::parse(&result, 1048576).unwrap().value()["content"][0]["text"],
            "written"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("task-effect.txt")).unwrap(),
            "once"
        );
        client.close().await.unwrap();
    }
}
