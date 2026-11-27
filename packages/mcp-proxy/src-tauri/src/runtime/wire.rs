//! Admission and canonical serialization for the existing v1 aggregation protocol.
use crate::RuntimeError;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Opaque admitted JSON: caller cannot silently lose UTF-16 data in serde strings.
pub struct AdmittedFrame {
    json: crate::json::Json,
}
impl std::fmt::Debug for AdmittedFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AdmittedFrame")
    }
}
impl AdmittedFrame {
    /// Routing metadata is scalar; opaque tool data must use json_field instead.
    pub fn string_field(&self, name: &str) -> Option<&str> {
        self.json
            .value
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !self.json.strings.is_encoded(text))
    }
    /// Extract a payload as JSON without replacing lone UTF-16 units or interpreting user data.
    pub fn json_field(&self, name: &str) -> Option<String> {
        self.json
            .value
            .get(name)
            .map(|value| self.json.strings.stringify(value))
    }
    pub fn canonical_json(&self) -> String {
        self.json.strings.stringify(&self.json.value)
    }
    /// Ordinary Unicode projection only. Use JSON forwarding when this returns None.
    pub fn scalar_value(&self) -> Option<&Value> {
        if self.json.strings.is_empty() {
            Some(&self.json.value)
        } else {
            None
        }
    }
    pub fn catalog_fingerprint(&self) -> Result<String, RuntimeError> {
        if self.json.value["kind"] != "catalog" {
            return Err(RuntimeError::InvalidFrame);
        }
        Ok(format!(
            "{:x}",
            Sha256::digest(self.canonical_json().as_bytes())
        ))
    }
}
pub fn decode_frame(text: &str, max_bytes: usize) -> Result<AdmittedFrame, RuntimeError> {
    if max_bytes == 0 || max_bytes as u128 > 9_007_199_254_740_991 {
        return Err(RuntimeError::InvalidLimit);
    }
    if text.len() > max_bytes {
        return Err(RuntimeError::TooLarge);
    }
    let mut json = crate::json::parse(text)?;
    match json.value["kind"].as_str() {
        Some("challenge") => {
            if let Some(value) = json.value.get_mut("origin") {
                normalize_url_value(value, &mut json.strings);
            }
        }
        Some("catalog") => {
            if let Some(tools) = json.value.get_mut("tools") {
                crate::json::clean_records(tools)
            }
            if let Some(services) = json.value.get_mut("services").and_then(Value::as_array_mut) {
                for service in services {
                    if let Some(roots) = service.get_mut("roots").and_then(Value::as_array_mut) {
                        for value in roots {
                            normalize_url_value(value, &mut json.strings);
                        }
                    }
                    if let Some(info) = service.get_mut("serverInfo") {
                        crate::json::clean_records(info)
                    }
                }
            }
        }
        Some("invoke") => {
            if let Some(v) = json.value.get_mut("args") {
                crate::json::clean_records(v)
            }
        }
        Some("result") => {
            if let Some(v) = json.value.get_mut("result") {
                crate::json::clean_records(v)
            }
        }
        Some("callback") => {
            if let Some(v) = json.value.get_mut("params") {
                crate::json::clean_records(v)
            }
        }
        Some("callback-result") => {
            if let Some(v) = json.value.get_mut("response") {
                crate::json::clean_records(v)
            }
        }
        _ => {}
    }
    validate_with_strings(&json.value, &json.strings)?;
    Ok(AdmittedFrame { json })
}
fn normalize_url_value(value: &mut Value, strings: &mut crate::json::Strings) {
    if let Some(text) = value.as_str() {
        *value = Value::String(strings.normalize_url(text));
    }
}
fn text(value: &Value) -> bool {
    value.is_string()
}
fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}
fn object(value: &Value) -> bool {
    value.is_object()
}
fn member(value: &Value, field: &str, check: fn(&Value) -> bool) -> bool {
    value.get(field).is_some_and(check)
}
fn optional(value: &Value, field: &str, check: fn(&Value) -> bool) -> bool {
    value.get(field).is_none_or(check)
}
fn fields(value: &Value, required: &[&str], allowed: &[&str], strict: bool) -> bool {
    value.as_object().is_some_and(|object| {
        required.iter().all(|name| object.contains_key(*name))
            && (!strict
                || object
                    .keys()
                    .all(|key| required.contains(&key.as_str()) || allowed.contains(&key.as_str())))
    })
}
fn identity(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
    })
}
fn service(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 32
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    })
}
fn one_of(value: &Value, choices: &[&str]) -> bool {
    value.as_str().is_some_and(|s| choices.contains(&s))
}
fn valid_url(value: &Value, strings: &crate::json::Strings) -> bool {
    value
        .as_str()
        .is_some_and(|s| url::Url::parse(&strings.lossy(s)).is_ok())
}
fn roots(value: &Value, strings: &crate::json::Strings) -> bool {
    value.as_array().is_some_and(|a| {
        a.iter().all(|v| {
            v.as_str()
                .and_then(|s| url::Url::parse(&strings.lossy(s)).ok())
                .is_some_and(|url| url.scheme() == "file")
        })
    })
}
fn catalog_service(value: &Value, strings: &crate::json::Strings) -> bool {
    fields(
        value,
        &["service"],
        &[
            "instructions",
            "serverInfo",
            "incarnation",
            "directory",
            "roots",
        ],
        true,
    ) && member(value, "service", service)
        && optional(value, "instructions", text)
        && optional(value, "serverInfo", object)
        && optional(value, "incarnation", identity)
        && optional(value, "directory", nonempty)
        && value.get("roots").is_none_or(|v| roots(v, strings))
}
fn tool(value: &Value) -> bool {
    fields(value, &["service", "name", "inputSchema"], &[], false)
        && member(value, "service", service)
        && member(value, "name", nonempty)
        && member(value, "inputSchema", object)
        && optional(value, "description", text)
        && ["outputSchema", "annotations", "execution", "_meta"]
            .iter()
            .all(|field| optional(value, field, object))
}
fn result(value: &Value) -> bool {
    fields(value, &["content"], &[], false)
        && value["content"]
            .as_array()
            .is_some_and(|a| a.iter().all(object))
        && optional(value, "isError", Value::is_boolean)
        && optional(value, "_meta", object)
}
fn catalog(value: &Value, strings: &crate::json::Strings) -> bool {
    let Some(services) = value["services"].as_array() else {
        return false;
    };
    let Some(tools) = value["tools"].as_array() else {
        return false;
    };
    if !services.iter().all(|v| catalog_service(v, strings)) || !tools.iter().all(tool) {
        return false;
    }
    let mut aliases = HashSet::new();
    for entry in services {
        if !aliases.insert(entry["service"].as_str().unwrap()) {
            return false;
        }
    }
    let mut names = HashSet::new();
    tools.iter().all(|tool| {
        aliases.contains(tool["service"].as_str().unwrap())
            && names.insert((
                tool["service"].as_str().unwrap(),
                tool["name"].as_str().unwrap(),
            ))
    })
}

pub(crate) fn validate_frame(value: &Value) -> Result<(), RuntimeError> {
    validate_with_strings(value, &crate::json::Strings::default())
}
fn validate_with_strings(
    value: &Value,
    strings: &crate::json::Strings,
) -> Result<(), RuntimeError> {
    let kind = value["kind"].as_str().ok_or(RuntimeError::InvalidFrame)?;
    let required: &[&str] = match kind {
        "challenge" => &["generation", "nonce", "origin"],
        "register" => &["endpointId", "publicKey", "signature"],
        "ready" => &["endpointId", "generation"],
        "catalog" => &["revision", "services", "tools"],
        "catalog-accepted" => &["revision"],
        "catalog-rejected" => &["revision", "code"],
        "invoke" => &[
            "id",
            "generation",
            "revision",
            "service",
            "name",
            "args",
            "timeoutMs",
        ],
        "result" => &["id", "generation", "result"],
        "failure" => &["id", "generation", "code", "message"],
        "cancel" => &["id", "generation"],
        "callback" => &["id", "parent", "generation", "method", "params"],
        "callback-cancel" => &["id", "parent", "generation"],
        "callback-result" => &["id", "parent", "generation", "response"],
        "callback-failure" => &["id", "parent", "generation", "code"],
        "association" => &["requestId"],
        "ping" | "pong" => &[],
        _ => return Err(RuntimeError::InvalidFrame),
    };
    let Some(map) = value.as_object() else {
        return Err(RuntimeError::InvalidFrame);
    };
    if value["v"].as_f64() != Some(1.0)
        || !map.contains_key("kind")
        || !required.iter().all(|key| map.contains_key(*key))
        || !map
            .keys()
            .all(|key| key == "v" || key == "kind" || required.contains(&key.as_str()))
    {
        return Err(RuntimeError::InvalidFrame);
    }
    for key in [
        "generation",
        "nonce",
        "endpointId",
        "revision",
        "id",
        "parent",
        "requestId",
    ] {
        if map.contains_key(key) && !identity(&value[key]) {
            return Err(RuntimeError::InvalidFrame);
        }
    }
    let valid = match kind {
        "challenge" => value.get("origin").is_some_and(|v| valid_url(v, strings)),
        "register" => member(value, "publicKey", nonempty) && member(value, "signature", nonempty),
        "catalog" => catalog(value, strings),
        "catalog-rejected" => one_of(
            &value["code"],
            &["invalid-catalog", "conflict", "unavailable"],
        ),
        "invoke" => {
            member(value, "service", service)
                && member(value, "name", nonempty)
                && member(value, "args", object)
                && value["timeoutMs"]
                    .as_f64()
                    .is_some_and(|n| n.fract() == 0.0 && n > 0.0 && n <= 2_147_483_647.0)
        }
        "result" => result(&value["result"]),
        "failure" => {
            one_of(
                &value["code"],
                &["unavailable", "failed", "unknown", "cancelled"],
            ) && member(value, "message", text)
        }
        "callback" => {
            one_of(&value["method"], &["sampling", "elicitation"])
                && member(value, "params", object)
        }
        "callback-result" => member(value, "response", object),
        "callback-failure" => one_of(
            &value["code"],
            &["failed", "cancelled", "expired", "unsupported", "unknown"],
        ),
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(RuntimeError::InvalidFrame)
    }
}

pub(crate) fn json_stringify(value: &Value) -> String {
    crate::json::Strings::default().stringify(value)
}
pub fn catalog_fingerprint(value: &Value) -> Result<String, RuntimeError> {
    validate_frame(value)?;
    if value["kind"] != "catalog" {
        return Err(RuntimeError::InvalidFrame);
    }
    Ok(format!(
        "{:x}",
        Sha256::digest(json_stringify(value).as_bytes())
    ))
}

pub fn canonical_frame(text: &str, max_bytes: usize) -> Result<String, RuntimeError> {
    decode_frame(text, max_bytes).map(|v| v.canonical_json())
}
