//! Dispatch native internal roles before GUI/single-instance initialization.
use crate::{
    host::{Host, Launch},
    service, RuntimeError,
};
use serde_json::Value;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
pub fn dispatch(args: &[String]) -> Option<i32> {
    let role = args.first()?.as_str();
    if ![
        "--service",
        "--desktop-host",
        "--recover-shutdown",
        "--admin",
        "--control",
    ]
    .contains(&role)
    {
        return None;
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return Some(1),
    };
    let result = runtime.block_on(async {
        match role {
            "--control" if args.len() == 2 => {
                let value = crate::inspect::run(&args[1]).await?;
                println!("{value}");
                Ok(())
            }
            "--admin" if args.len() == 2 => {
                crate::cli::run(
                    serde_json::from_str(&args[1]).map_err(|_| RuntimeError::InvalidSettings)?,
                )
                .await
            }
            "--service" if args.len() == 2 => {
                let options =
                    serde_json::from_str(&args[1]).map_err(|_| RuntimeError::InvalidSettings)?;
                service::runner::run(options, tokio_util::sync::CancellationToken::new()).await
            }
            "--desktop-host" if args.len() == 1 => desktop().await,
            "--recover-shutdown" if args.len() == 2 => {
                let owner: Value =
                    serde_json::from_str(&args[1]).map_err(|_| RuntimeError::InvalidSettings)?;
                let identity = crate::control::Identity {
                    pid: owner["pid"]
                        .as_u64()
                        .and_then(|pid| u32::try_from(pid).ok())
                        .filter(|pid| *pid > 0)
                        .ok_or(RuntimeError::InvalidSettings)?,
                    created: owner["created"]
                        .as_str()
                        .ok_or(RuntimeError::InvalidSettings)?
                        .into(),
                    image: owner["image"]
                        .as_str()
                        .ok_or(RuntimeError::InvalidSettings)?
                        .into(),
                };
                let options = service::Options {
                    legacy_home: None,
                    settings: owner["settingsFile"]
                        .as_str()
                        .ok_or(RuntimeError::InvalidSettings)?
                        .into(),
                    data: std::path::PathBuf::new(),
                    workspace: std::path::PathBuf::new(),
                    resources: None,
                    cwd: std::env::current_dir().map_err(|_| RuntimeError::Unavailable)?,
                };
                crate::host::stop_service(
                    &options,
                    &std::env::current_exe().map_err(|_| RuntimeError::Unavailable)?,
                    &identity,
                )
                .await
            }
            _ => Err(RuntimeError::InvalidSettings),
        }
    });
    if result.is_err() {
        eprintln!("mcp-proxy: native operation failed");
    }
    runtime.shutdown_background();
    Some(if result.is_ok() { 0 } else { 1 })
}
async fn desktop() -> Result<(), RuntimeError> {
    let (out, mut output) = tokio::sync::mpsc::channel::<Value>(256);
    let emit = out.clone();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(value) = output.recv().await {
            let mut bytes = serde_json::to_vec(&value).map_err(|_| RuntimeError::InvalidFrame)?;
            if bytes.len() > 1048575 {
                return Err(RuntimeError::TooLarge);
            }
            bytes.push(b'\n');
            stdout
                .write_all(&bytes)
                .await
                .map_err(|_| RuntimeError::Unavailable)?;
            stdout
                .flush()
                .await
                .map_err(|_| RuntimeError::Unavailable)?;
        }
        Ok::<_, RuntimeError>(())
    });
    let mut input = tokio::io::BufReader::new(tokio::io::stdin());
    let host = Arc::new(tokio::sync::Mutex::new(None::<Arc<Host>>));
    let mut jobs = tokio::task::JoinSet::new();
    let stop = tokio_util::sync::CancellationToken::new();
    loop {
        let line = tokio::select! {_=stop.cancelled()=>break,line=crate::control::read_line(&mut input,1048576)=>match line{Ok(line)=>line,Err(_)=>break}};
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(_) => continue,
        };
        let Some(id) = request["id"].as_u64().filter(|id| *id > 0) else {
            continue;
        };
        while jobs.try_join_next().is_some() {}
        if jobs.len() >= 128 {
            if out.send(serde_json::json!({"id":id,"ok":false,"error":"Local desktop operation failed"})).await.is_err(){break;}
            continue;
        }
        let host = host.clone();
        let out = out.clone();
        let emit = emit.clone();
        let stop = stop.clone();
        jobs.spawn(async move {
            let shutdown = request["command"] == "shutdown";
            let result = async {
                if request["command"] == "start" {
                    let launch: Launch = serde_json::from_value(request["payload"].clone())
                        .map_err(|_| RuntimeError::InvalidSettings)?;
                    let event_stop = stop.clone();
                    let send = Arc::new(move |event: &str, payload: Value| {
                        if emit
                            .try_send(serde_json::json!({"event":event,"payload":payload}))
                            .is_err()
                        {
                            event_stop.cancel();
                        }
                    });
                    let next = Host::new(launch, send)?;
                    {
                        let mut current = host.lock().await;
                        if stop.is_cancelled() {
                            return Err(RuntimeError::Cancelled);
                        }
                        if current.is_some() {
                            return Err(RuntimeError::Unavailable);
                        }
                        *current = Some(next.clone());
                    }
                    return next.start().await;
                }
                let current = host.lock().await.clone();
                let Some(host) = current else {
                    return if shutdown {
                        Ok(Value::Null)
                    } else {
                        Err(RuntimeError::Unavailable)
                    };
                };
                match request["command"].as_str() {
                    Some("manage") => host.manage(request["payload"].clone()).await,
                    Some("activate") => {
                        host.activate(
                            request["payload"]
                                .as_str()
                                .ok_or(RuntimeError::InvalidActivation)?,
                        )
                        .await?;
                        Ok(Value::Null)
                    }
                    Some("register") => {
                        host.register().await?;
                        Ok(Value::Null)
                    }
                    Some("shutdown") => {
                        host.close().await?;
                        Ok(Value::Null)
                    }
                    _ => Err(RuntimeError::InvalidFrame),
                }
            }
            .await;
            let ok = result.is_ok();
            let response = match result {
                Ok(result) => serde_json::json!({"id":id,"ok":true,"result":result}),
                Err(_) => {
                    serde_json::json!({"id":id,"ok":false,"error":"Local desktop operation failed"})
                }
            };
            if out.send(response).await.is_err() || shutdown && ok {
                stop.cancel();
            }
        });
    }
    stop.cancel();
    if let Some(host) = host.lock().await.clone() {
        host.close().await?;
    }
    while jobs.join_next().await.is_some() {}
    drop(host);
    drop(out);
    drop(emit);
    writer.await.map_err(|_| RuntimeError::Unavailable)??;
    Ok(())
}
