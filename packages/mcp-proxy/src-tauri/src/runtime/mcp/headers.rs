//! Modern SDK tool-argument header mirroring from the pinned tool definition.
use super::codec::Document;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::HashSet;
const EXCLUDED: &[&str] = &[
    "items",
    "prefixItems",
    "contains",
    "additionalProperties",
    "unevaluatedProperties",
    "unevaluatedItems",
    "propertyNames",
    "patternProperties",
    "dependentSchemas",
    "oneOf",
    "anyOf",
    "allOf",
    "not",
    "if",
    "then",
    "else",
    "$defs",
    "definitions",
];
pub(super) fn mirrored(tool: &Document, args: &Document) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let mut seen = HashSet::new();
    let mut pending = vec![(&tool.value()["inputSchema"], Vec::<Vec<u16>>::new(), true)];
    while let Some((node, path, reachable)) = pending.pop() {
        if path.len() > 128 {
            return HeaderMap::new();
        }
        let Some(schema) = node.as_object() else {
            continue;
        };
        if let Some(name) = schema.get("x-mcp-header") {
            let Some(name) = name.as_str() else {
                return HeaderMap::new();
            };
            let valid_name = !name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c));
            if !reachable
                || path.is_empty()
                || !valid_name
                || !matches!(
                    schema.get("type").and_then(Value::as_str),
                    Some("string" | "integer" | "boolean" | "number")
                )
                || !seen.insert(name.to_ascii_lowercase())
            {
                return HeaderMap::new();
            }
            if let Some(value) = args.header_path(&path) {
                let Ok(name) = HeaderName::from_bytes(format!("Mcp-Param-{name}").as_bytes())
                else {
                    return HeaderMap::new();
                };
                let Ok(value) =
                    HeaderValue::from_str(&super::transport::http::encoded_name(&value))
                else {
                    return HeaderMap::new();
                };
                headers.insert(name, value);
            }
        }
        if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
            for (key, child) in properties {
                let mut path = path.clone();
                path.push(tool.units(key));
                pending.push((child, path, reachable));
            }
        }
        for key in EXCLUDED {
            if let Some(sub) = schema.get(*key) {
                let mut excluded = path.clone();
                excluded.push(Vec::new());
                if let Some(branches) = sub.as_array() {
                    for branch in branches {
                        pending.push((branch, excluded.clone(), false));
                    }
                } else if [
                    "patternProperties",
                    "dependentSchemas",
                    "$defs",
                    "definitions",
                ]
                .contains(key)
                {
                    if let Some(branches) = sub.as_object() {
                        for branch in branches.values() {
                            pending.push((branch, excluded.clone(), false));
                        }
                    }
                } else {
                    pending.push((sub, excluded, false));
                }
            }
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirrors_nested_primitives_with_sdk_encoding_and_lossless_property_names() {
        let tool=Document::parse(r#"{"inputSchema":{"type":"object","properties":{"tenant":{"type":"string","x-mcp-header":"Tenant"},"nested":{"type":"object","properties":{"count":{"type":"integer","x-mcp-header":"Count"}}},"\ud800":{"type":"string","x-mcp-header":"Surrogate"},"unsafe":{"type":"integer","x-mcp-header":"Unsafe"}}}}"#,1048576).unwrap();
        let args=Document::parse(r#"{"tenant":" 中 ","nested":{"count":12},"\ud800":"\ud800","unsafe":9007199254740992}"#,1048576).unwrap();
        let result = mirrored(&tool, &args);
        assert_eq!(result["mcp-param-tenant"], "=?base64?IOS4rSA=?=");
        assert_eq!(result["mcp-param-count"], "12");
        assert_eq!(result["mcp-param-surrogate"], "=?base64?77+9?=");
        assert!(!result.contains_key("mcp-param-unsafe"));
    }
    #[test]
    fn invalid_annotation_anywhere_suppresses_the_whole_scan() {
        for invalid in [
            r#""x-mcp-header":"Root""#,
            r#""$defs":{"unused":{"type":"string","x-mcp-header":"Hidden"}}"#,
            r#""properties":{"second":{"type":"string","x-mcp-header":"tenant"},"first":{"type":"string","x-mcp-header":"Tenant"}}"#,
            r#""items":{"type":"string","x-mcp-header":"Array"}"#,
        ] {
            let tool=Document::parse(&format!(r#"{{"inputSchema":{{"properties":{{"tenant":{{"type":"string","x-mcp-header":"Tenant"}}}},{invalid}}}}}"#),1048576).unwrap();
            let args =
                Document::parse(r#"{"tenant":"safe","first":"a","second":"b"}"#, 1048576).unwrap();
            assert!(mirrored(&tool, &args).is_empty());
        }
    }
}
