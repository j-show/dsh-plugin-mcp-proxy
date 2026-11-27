//! Validate activation arguments without trusting or echoing one-use ticket material.
use crate::RuntimeError;
use serde_json::{json, Value};
use url::Url;

pub fn parse_activation(text: &str) -> Result<Value, RuntimeError> {
    let checked = || -> Option<Value> {
        if text.len() > 4096 || text.chars().any(|ch| ch <= '\u{20}' || ch == '\u{7f}') {
            return None;
        }
        let url = Url::parse(text).ok()?;
        let id = url.path().strip_prefix('/')?;
        if url.scheme() != "mcp-proxy"
            || url.host_str()? != "associate"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some_and(|s| !s.is_empty())
            || id.len() != 43
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return None;
        }
        if url.query().is_none_or(str::is_empty) {
            return Some(json!({"kind":"legacy","requestId":id}));
        }
        let pairs: Vec<_> = url.query_pairs().collect();
        if pairs.len() != 2 || pairs.iter().any(|(key, _)| key != "v" && key != "origin") {
            return None;
        }
        if pairs.iter().find(|(key, _)| key == "v")?.1 != "2" {
            return None;
        }
        let origin = &pairs.iter().find(|(key, _)| key == "origin")?.1;
        let parsed = Url::parse(origin).ok()?;
        if parsed.scheme() != "https" || parsed.origin().ascii_serialization() != origin.as_ref() {
            return None;
        }
        Some(json!({"kind":"pair","requestId":id,"origin":origin}))
    };
    checked().ok_or(RuntimeError::InvalidActivation)
}
