//! Read-only v2 configuration admission and native path resolution.
use crate::RuntimeError;
use serde_json::Value;
use std::collections::HashSet;

/// Admit the previous unversioned local settings before constructing the v2 snapshot.
pub fn migrate_legacy(
    value: &Value,
    parent: &std::path::Path,
    identity_ref: &str,
) -> Result<Value, RuntimeError> {
    use sha2::{Digest, Sha256};
    if !fields(
        value,
        &["server", "directory", "identityFile", "services"],
        &[],
    ) || !fields(&value["server"], &["origin", "credentialRef"], &["caFile"])
        || !credential_ref(&Value::String(identity_ref.to_owned()))
    {
        return Err(RuntimeError::InvalidSettings);
    }
    let mut entry = value["server"].clone();
    if !origin(&entry["origin"]) {
        return Err(RuntimeError::InvalidSettings);
    }
    let origin = crate::json::normalize_url_text(entry["origin"].as_str().unwrap());
    entry["id"] = format!("legacy-{:x}", Sha256::digest(origin.as_bytes())).into();
    entry["mode"] = "legacy".into();
    entry["identityRef"] = identity_ref.into();
    entry["enabled"] = true.into();
    resolve_settings(
        &serde_json::json!({
            "version": 2, "directory": value["directory"], "identityFile": value["identityFile"],
            "services": value["services"], "servers": [entry],
        }),
        parent,
    )
}

/// Resolve a detached settings snapshot without reading configuration or credentials.
pub fn resolve_settings(value: &Value, parent: &std::path::Path) -> Result<Value, RuntimeError> {
    validate_settings(value)?;
    if !parent.is_absolute() {
        return Err(RuntimeError::InvalidSettings);
    }
    let mut result = value.clone();
    let directory = resolve_path(parent, value["directory"].as_str().unwrap())?;
    result["directory"] = directory.clone().into();
    result["identityFile"] = resolve_path(parent, value["identityFile"].as_str().unwrap())?.into();
    for entry in result["servers"].as_array_mut().unwrap() {
        entry["origin"] = crate::json::normalize_url_text(entry["origin"].as_str().unwrap()).into();
        if let Some(ca) = entry.get("caFile") {
            entry["caFile"] = resolve_path(parent, ca.as_str().unwrap())?.into();
        }
    }
    for entry in result["services"].as_array_mut().unwrap() {
        let base = std::path::Path::new(&directory);
        let cwd = resolve_path(base, entry.get("cwd").and_then(Value::as_str).unwrap_or(""))?;
        let roots = match entry.get("roots") {
            Some(roots) => roots
                .as_array()
                .unwrap()
                .iter()
                .map(|root| resolve_path(base, root.as_str().unwrap()).map(Value::String))
                .collect::<Result<Vec<_>, _>>()?,
            None => vec![Value::String(cwd.clone())],
        };
        entry["cwd"] = cwd.into();
        entry["roots"] = roots.into();
        let object = entry.as_object_mut().unwrap();
        if object["transport"] == "stdio" {
            object
                .entry("args")
                .or_insert_with(|| serde_json::json!([]));
            object.entry("env").or_insert_with(|| serde_json::json!({}));
        } else {
            object
                .entry("headers")
                .or_insert_with(|| serde_json::json!({}));
            object.insert(
                "url".into(),
                crate::json::normalize_url_text(object["url"].as_str().unwrap()).into(),
            );
        }
        // z.record omits this reserved property; retain all other keys verbatim.
        for field in ["env", "headers"] {
            if let Some(map) = object.get_mut(field).and_then(Value::as_object_mut) {
                map.remove("__proto__");
            }
        }
    }
    Ok(result)
}

pub fn resolve_path(parent: &std::path::Path, value: &str) -> Result<String, RuntimeError> {
    use std::path::{Component, PathBuf};
    // absolute uses the native Windows drive/current-directory rules. Unlike canonicalize,
    // this does not require a path to exist or follow a filesystem link.
    let input = std::path::Path::new(value);
    #[cfg(windows)]
    let input = {
        use std::path::Prefix;
        match (input.components().next(), parent.components().next()) {
            (Some(Component::Prefix(a)), Some(Component::Prefix(b)))
                if !input.has_root()
                    && matches!((a.kind(), b.kind()),
                    (Prefix::Disk(x), Prefix::Disk(y)) if x.eq_ignore_ascii_case(&y)) =>
            {
                input
                    .strip_prefix(a.as_os_str())
                    .map_err(|_| RuntimeError::InvalidSettings)?
            }
            _ => input,
        }
    };
    let absolute =
        std::path::absolute(parent.join(input)).map_err(|_| RuntimeError::InvalidSettings)?;
    let mut normalized = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(part.as_os_str()),
        }
    }
    let result = normalized
        .into_os_string()
        .into_string()
        .map_err(|_| RuntimeError::InvalidSettings)?;
    #[cfg(windows)]
    let result = {
        // Node retains the explicit drive letter's spelling, including drive-relative input.
        let bytes = value.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            format!("{}{}", &value[..1], &result[1..])
        } else {
            result
        }
    };
    Ok(result)
}

fn fields(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|o| {
        required.iter().all(|key| o.contains_key(*key))
            && o.keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}
fn optional(value: &Value, key: &str, check: fn(&Value) -> bool) -> bool {
    value.get(key).is_none_or(check)
}
fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|v| !v.is_empty())
}
fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|values| values.iter().all(Value::is_string))
}
fn string_map(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|values| values.values().all(Value::is_string))
}
fn alias(value: &Value, max: usize) -> bool {
    value.as_str().is_some_and(|v| {
        !v.is_empty()
            && v.len() <= max
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    })
}
fn credential_ref(value: &Value) -> bool {
    value.as_str().is_some_and(|v| {
        v.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}
fn origin(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|s| {
            let normalized = crate::json::normalize_url_text(s);
            url::Url::parse(&normalized)
                .ok()
                .map(|url| (normalized, url))
        })
        .is_some_and(|(s, url)| url.scheme() == "https" && url.origin().ascii_serialization() == s)
}
fn upgrade_path(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() > 1
            && s.starts_with('/')
            && s.bytes()
                .skip(1)
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
    })
}
fn local_service(value: &Value) -> bool {
    if !alias(&value["service"], 32)
        || !optional(value, "cwd", Value::is_string)
        || !optional(value, "roots", strings)
    {
        return false;
    }
    match value["transport"].as_str() {
        Some("stdio") => {
            fields(
                value,
                &["service", "transport", "command"],
                &["cwd", "roots", "args", "env"],
            ) && nonempty(&value["command"])
                && optional(value, "args", strings)
                && optional(value, "env", string_map)
        }
        Some("streamable-http" | "sse") => {
            if !fields(
                value,
                &["service", "transport", "url"],
                &["cwd", "roots", "headers"],
            ) || !optional(value, "headers", string_map)
            {
                return false;
            }
            value["url"]
                .as_str()
                .and_then(|s| url::Url::parse(&crate::json::normalize_url_text(s)).ok())
                .is_some_and(|url| {
                    ["http", "https"].contains(&url.scheme())
                        && url.username().is_empty()
                        && url.password().unwrap_or("").is_empty()
                })
        }
        _ => false,
    }
}
fn server(value: &Value) -> bool {
    let common = ["id", "origin", "enabled", "identityRef", "mode"];
    let optionals = ["caFile", "upgradePath"];
    let valid_shape = match value["mode"].as_str() {
        Some("device") => fields(value, &common, &optionals),
        Some("legacy") => {
            fields(
                value,
                &[
                    "id",
                    "origin",
                    "enabled",
                    "identityRef",
                    "mode",
                    "credentialRef",
                ],
                &optionals,
            ) && credential_ref(&value["credentialRef"])
        }
        _ => false,
    };
    valid_shape
        && alias(&value["id"], 128)
        && origin(&value["origin"])
        && value["enabled"].is_boolean()
        && credential_ref(&value["identityRef"])
        && optional(value, "caFile", nonempty)
        && optional(value, "upgradePath", upgrade_path)
}

/// Validate only; never read, modify, migrate or log a caller's configuration/credentials.
pub fn validate_settings(value: &Value) -> Result<(), RuntimeError> {
    if !fields(
        value,
        &[
            "version",
            "directory",
            "identityFile",
            "services",
            "servers",
        ],
        &[],
    ) || value["version"].as_f64() != Some(2.0)
        || !nonempty(&value["directory"])
        || !nonempty(&value["identityFile"])
    {
        return Err(RuntimeError::InvalidSettings);
    }
    let services = value["services"]
        .as_array()
        .ok_or(RuntimeError::InvalidSettings)?;
    let servers = value["servers"]
        .as_array()
        .ok_or(RuntimeError::InvalidSettings)?;
    let mut aliases = HashSet::new();
    if !services
        .iter()
        .all(|value| local_service(value) && aliases.insert(value["service"].as_str().unwrap()))
    {
        return Err(RuntimeError::InvalidSettings);
    }
    let mut ids = HashSet::new();
    let mut origins = HashSet::new();
    if !servers.iter().all(|value| {
        server(value)
            && ids.insert(value["id"].as_str().unwrap())
            && origins.insert(crate::json::normalize_url_text(
                value["origin"].as_str().unwrap(),
            ))
    }) {
        return Err(RuntimeError::InvalidSettings);
    }
    Ok(())
}
