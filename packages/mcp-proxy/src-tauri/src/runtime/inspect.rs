//! Native control client for maintenance/acceptance tools, with OS peer verification.
use crate::{
    control::{self, Identity},
    host,
    service::Options,
    RuntimeError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    settings_file: PathBuf,
    kind: String,
    command: Option<Value>,
    expected: Option<Identity>,
}
pub(crate) async fn run(raw: &str) -> Result<Value, RuntimeError> {
    if raw.len() > 1048576 {
        return Err(RuntimeError::TooLarge);
    }
    let request: Request = serde_json::from_str(raw).map_err(|_| RuntimeError::InvalidFrame)?;
    if !request.settings_file.is_absolute()
        || request.expected.as_ref().is_some_and(|identity| {
            identity.pid == 0 || identity.created.is_empty() || !identity.image.is_absolute()
        })
        || !matches!(request.kind.as_str(), "status" | "manage" | "stop")
        || ((request.kind == "manage") != request.command.is_some())
    {
        return Err(RuntimeError::InvalidFrame);
    }
    let exe = std::env::current_exe().map_err(|_| RuntimeError::Unavailable)?;
    let options = Options {
        settings: request.settings_file,
        legacy_home: None,
        data: PathBuf::new(),
        workspace: PathBuf::new(),
        resources: None,
        cwd: std::env::current_dir().map_err(|_| RuntimeError::Unavailable)?,
    };
    if request.kind == "stop" {
        let expected = request.expected.ok_or(RuntimeError::InvalidFrame)?;
        host::stop_service(&options, &exe, &expected).await?;
        return Ok(json!({"identity":expected,"stopped":true}));
    }
    let (identity, ready) = host::status(&options, &exe, request.expected.as_ref()).await?;
    if request.kind == "status" {
        return Ok(json!({"identity":identity,"pid":identity.pid,"ready":ready}));
    }
    let frame = format!("MANAGE {}\n", request.command.unwrap());
    let (line, _) = control::exchange(
        control::address(),
        &frame,
        1048576,
        Duration::from_secs(60),
        &exe,
        Some(&identity),
    )
    .await?;
    let envelope: Value = serde_json::from_str(&line).map_err(|_| RuntimeError::InvalidFrame)?;
    if envelope["ok"] != true {
        return Err(RuntimeError::Unavailable);
    }
    let reply = envelope["value"].clone();
    if reply["ok"] == true
        && (reply["snapshot"]["pid"] != identity.pid
            || reply["snapshot"]["version"] != 2
            || reply["snapshot"]["settingsFile"]
                .as_str()
                .is_none_or(|file| !host::same_path(std::path::Path::new(file), &options.settings)))
    {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(json!({"identity":identity,"reply":reply}))
}
