//! In-memory credential document editing; no access to installation files.
use crate::RuntimeError;
use serde_json::{Map, Value};
use yaml_edit::{AnchorRegistry, Mapping, YamlFile, YamlNode};

/// The provider's one recognized pre-release layout: scalar reference pairs,
/// without aliases/directives. Preserve all original spelling and comments.
pub(crate) fn flat_migration(text: &str) -> Option<String> {
    if text.len() > 1048576
        || text.split('\n').any(|line| {
            line.starts_with(['%']) || line.starts_with("---") || line.starts_with("...")
        })
    {
        return None;
    }
    let parsed = YamlFile::parse(text);
    if parsed.has_errors() {
        return None;
    }
    let file = parsed.tree();
    let documents = file.documents().collect::<Vec<_>>();
    if documents.len() != 1 {
        return None;
    }
    let map = documents[0].as_mapping()?;
    let anchors = AnchorRegistry::from_document(&documents[0]);
    let mut names = std::collections::HashSet::new();
    for (key, value) in map.iter() {
        if !matches!(key, YamlNode::Scalar(_) | YamlNode::TaggedNode(_))
            || !matches!(value, YamlNode::Scalar(_) | YamlNode::TaggedNode(_))
        {
            return None;
        }
        let mut budget = ExpansionBudget {
            nodes: 100000,
            bytes: 8 * 1048576,
        };
        let key = node_json(&key, 0, &anchors, &mut budget).ok()?;
        let key = key.as_str()?;
        if key == "version" || !reference_name(key) || !names.insert(key.to_owned()) {
            return None;
        }
        let value = node_json(&value, 0, &anchors, &mut budget).ok()?;
        if !nonempty(&value) {
            return None;
        }
    }
    if names.is_empty() {
        return None;
    }
    let lines = text
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("  {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let rendered = format!(
        "version: 1\nrefs:\n{lines}{}",
        if text.ends_with('\n') { "" } else { "\n" }
    );
    parse(&rendered).ok()?;
    Some(rendered)
}

/// Read one managed reference. Environment precedence belongs to the service bootstrap.
pub fn read_reference(text: &str, name: &str) -> Result<Option<String>, RuntimeError> {
    if !reference_name(name) {
        return Err(RuntimeError::InvalidCredentials);
    }
    let file = parse(text)?;
    let Some(document) = file.document() else {
        return Ok(None);
    };
    let Some(map) = document.as_mapping() else {
        return Ok(None);
    };
    let root = mapping_json(&map, 0, &AnchorRegistry::from_document(&document))?;
    Ok(section(&root, "refs")?
        .and_then(|refs| refs.get(name))
        .and_then(Value::as_str)
        .map(str::to_owned))
}

/// Return edited text only. The caller owns permissions, locking and atomic publication.
pub fn set_reference(text: &str, name: &str, value: Option<&str>) -> Result<String, RuntimeError> {
    if !reference_name(name) || value == Some("") {
        return Err(RuntimeError::InvalidCredentials);
    }
    let file = parse(text)?;
    let before = snapshot(&file)?;
    let document = file.ensure_document();
    document.set("version", 1);
    let refs = match document.get("refs") {
        Some(YamlNode::Mapping(map)) => map,
        None => {
            document.set("refs", Mapping::new());
            document
                .get_mapping("refs")
                .ok_or(RuntimeError::InvalidCredentials)?
        }
        Some(YamlNode::Scalar(s)) if s.is_null() => {
            document.set("refs", Mapping::new());
            document
                .get_mapping("refs")
                .ok_or(RuntimeError::InvalidCredentials)?
        }
        // An alias can read as a section but must never be replaced as an absent section.
        _ => return Err(RuntimeError::InvalidCredentials),
    };
    match value {
        Some(value) => refs.set(name, value),
        None => {
            refs.remove(name);
        }
    }
    let rendered = file.to_string();
    // Never publish editor output that the reader cannot admit, or that changed its value.
    let check = parse(&rendered)?;
    let actual = check
        .document()
        .and_then(|doc| doc.get_mapping("refs"))
        .and_then(|map| map.get(name))
        .and_then(|node| node.as_scalar().map(|s| s.as_string()));
    if actual.as_deref() != value {
        return Err(RuntimeError::InvalidCredentials);
    }
    let after = snapshot(&check)?;
    for key in ["refs", "records"] {
        let mut before = section(&before, key)?.cloned().unwrap_or_default();
        let mut after = section(&after, key)?.cloned().unwrap_or_default();
        if key == "refs" {
            before.remove(name);
            after.remove(name);
        }
        if crate::wire::json_stringify(&Value::Object(before))
            != crate::wire::json_stringify(&Value::Object(after))
        {
            return Err(RuntimeError::InvalidCredentials);
        }
    }
    Ok(rendered)
}

fn snapshot(file: &YamlFile) -> Result<Map<String, Value>, RuntimeError> {
    let Some(doc) = file.document() else {
        return Ok(Map::new());
    };
    match doc.as_mapping() {
        Some(map) => mapping_json(&map, 0, &AnchorRegistry::from_document(&doc)),
        None if doc.as_scalar().is_some_and(|s| s.is_null()) => Ok(Map::new()),
        None => Err(RuntimeError::InvalidCredentials),
    }
}

fn reference_name(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn parse(text: &str) -> Result<YamlFile, RuntimeError> {
    if text.len() > 1_048_576 {
        return Err(RuntimeError::InvalidCredentials);
    }
    let parsed = YamlFile::parse(text);
    if parsed.has_errors() {
        return Err(RuntimeError::InvalidCredentials);
    }
    let file = parsed.tree();
    let documents: Vec<_> = file.documents().collect();
    if documents.len() > 1 {
        return Err(RuntimeError::InvalidCredentials);
    }
    let Some(document) = documents.first() else {
        return Ok(file);
    };
    let root = match document.as_mapping() {
        Some(root) => mapping_json(&root, 0, &AnchorRegistry::from_document(document))?,
        None if document.as_scalar().is_some_and(|s| s.is_null()) => Map::new(),
        None => return Err(RuntimeError::InvalidCredentials),
    };
    if root.is_empty() {
        return Ok(file);
    }
    if root.get("version").and_then(Value::as_f64) != Some(1.0)
        || root
            .keys()
            .any(|key| !["version", "refs", "records"].contains(&key.as_str()))
    {
        return Err(RuntimeError::InvalidCredentials);
    }
    if let Some(refs) = section(&root, "refs")? {
        if !refs
            .iter()
            .all(|(name, value)| reference_name(name) && nonempty(value))
        {
            return Err(RuntimeError::InvalidCredentials);
        }
    }
    if let Some(records) = section(&root, "records")? {
        if !records
            .iter()
            .all(|(key, record)| valid_record(key, record))
        {
            return Err(RuntimeError::InvalidCredentials);
        }
    }
    Ok(file)
}

fn section<'a>(
    root: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a Map<String, Value>>, RuntimeError> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map)),
        _ => Err(RuntimeError::InvalidCredentials),
    }
}
fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|v| !v.is_empty())
}
fn valid_record(key: &str, record: &Value) -> bool {
    let segments: Vec<_> = key.split('/').collect();
    if segments.len() != 2
        || !segments.iter().all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return false;
    }
    let Some(record) = record.as_object() else {
        return false;
    };
    match record.get("kind").and_then(Value::as_str) {
        Some("grant") => {
            record.contains_key("payload")
                && record
                    .keys()
                    .all(|k| ["kind", "payload"].contains(&k.as_str()))
        }
        Some("api-key") => {
            record
                .keys()
                .all(|k| ["kind", "key", "env"].contains(&k.as_str()))
                && record.get("key").is_none_or(nonempty)
                && record.get("env").is_none_or(|env| {
                    env.as_object().is_some_and(|env| {
                        env.iter().all(|(k, v)| reference_name(k) && nonempty(v))
                    })
                })
        }
        _ => false,
    }
}

fn mapping_json(
    map: &Mapping,
    depth: usize,
    anchors: &AnchorRegistry,
) -> Result<Map<String, Value>, RuntimeError> {
    mapping_json_inner(
        map,
        depth,
        anchors,
        &mut ExpansionBudget {
            nodes: 100_000,
            bytes: 8 * 1_048_576,
        },
    )
}

struct ExpansionBudget {
    nodes: usize,
    bytes: usize,
}
impl ExpansionBudget {
    fn string(&mut self, text: String) -> Result<Value, RuntimeError> {
        self.bytes = self
            .bytes
            .checked_sub(text.len())
            .ok_or(RuntimeError::InvalidCredentials)?;
        Ok(Value::String(text))
    }
}

fn mapping_json_inner(
    map: &Mapping,
    depth: usize,
    anchors: &AnchorRegistry,
    remaining: &mut ExpansionBudget,
) -> Result<Map<String, Value>, RuntimeError> {
    let mut result = Map::new();
    let mut count = 0;
    for (key, value) in map.iter() {
        let key = node_json(&key, depth + 1, anchors, remaining)?
            .as_str()
            .ok_or(RuntimeError::InvalidCredentials)?
            .to_owned();
        if result
            .insert(key, node_json(&value, depth + 1, anchors, remaining)?)
            .is_some()
        {
            return Err(RuntimeError::InvalidCredentials);
        }
        count += 1;
    }
    if count != map.entries().count() {
        return Err(RuntimeError::InvalidCredentials);
    }
    Ok(result)
}

fn node_json(
    node: &YamlNode,
    depth: usize,
    anchors: &AnchorRegistry,
    remaining: &mut ExpansionBudget,
) -> Result<Value, RuntimeError> {
    // Until alias/tag and unbounded-depth parity is established this is an isolated
    // migration API, never a replacement reader for a user's installation.
    if depth > 128 || remaining.nodes == 0 {
        return Err(RuntimeError::InvalidCredentials);
    }
    remaining.nodes -= 1;
    match node {
        YamlNode::Scalar(s) => {
            if s.is_null() {
                return Ok(Value::Null);
            }
            if let Some(value) = s.as_bool() {
                return Ok(value.into());
            }
            if let Some(value) = s.as_f64() {
                return serde_json::Number::from_f64(value)
                    .map(Value::Number)
                    .ok_or(RuntimeError::InvalidCredentials);
            }
            remaining.string(s.as_string())
        }
        YamlNode::Mapping(map) => {
            mapping_json_inner(map, depth, anchors, remaining).map(Value::Object)
        }
        YamlNode::Sequence(seq) => seq
            .values()
            .map(|v| node_json(&v, depth + 1, anchors, remaining))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        YamlNode::Alias(alias) => node_json(
            &anchors
                .resolve_alias(alias)
                .map_err(|_| RuntimeError::InvalidCredentials)?,
            depth + 1,
            anchors,
            remaining,
        ),
        YamlNode::TaggedNode(tag) => {
            if let Some(map) = tag.as_mapping() {
                return mapping_json_inner(&map, depth, anchors, remaining).map(Value::Object);
            }
            if let Some(seq) = tag.as_sequence() {
                return seq
                    .values()
                    .map(|node| node_json(&node, depth + 1, anchors, remaining))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array);
            }
            let text = tag.as_string().ok_or(RuntimeError::InvalidCredentials)?;
            let scalar = yaml_edit::ScalarValue::parse(text.clone());
            let resolved = tag.resolved_tag().ok_or(RuntimeError::InvalidCredentials)?;
            if resolved == "!!null" && scalar.scalar_type() == yaml_edit::ScalarType::Null {
                return Ok(Value::Null);
            }
            if let Some(value) = scalar.to_bool().filter(|_| resolved == "!!bool") {
                return Ok(value.into());
            }
            if let Some(value) = scalar
                .to_f64()
                .or_else(|| scalar.to_i64().map(|v| v as f64))
                .filter(|_| match resolved.as_str() {
                    "!!int" => scalar.scalar_type() == yaml_edit::ScalarType::Integer,
                    "!!float" => {
                        !(["0x", "0o"]
                            .iter()
                            .any(|prefix| text.trim_start_matches(['+', '-']).starts_with(prefix)))
                    }
                    _ => false,
                })
            {
                return serde_json::Number::from_f64(value)
                    .map(Value::Number)
                    .ok_or(RuntimeError::InvalidCredentials);
            }
            remaining.string(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flat_migration_matches_public_provider_vectors_and_preserves_original_lines() {
        let rows: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-credentials-v1.json"
        ))
        .unwrap();
        for row in rows.as_array().unwrap() {
            assert_eq!(
                flat_migration(row["text"].as_str().unwrap()).as_deref(),
                row.get("flatMigration").and_then(Value::as_str)
            );
        }
        let text="# legacy fixture\r\nAPP_KEY: 'unchanged' # retain\r\nOTHER: |\r\n  multi\r\n  line\r\n";
        let next = flat_migration(text).unwrap();
        assert!(next.contains("  APP_KEY: 'unchanged' # retain\r\n"));
        assert_eq!(
            read_reference(&next, "OTHER").unwrap().as_deref(),
            Some("multi\nline\n")
        );
        for text in [
            "APP_KEY: 123\n",
            "APP_KEY: ''\n",
            "APP_KEY: &key fixture\nOTHER: *key\n",
            "---\nAPP_KEY: fixture\n",
            "bad-name: fixture\n",
        ] {
            assert!(flat_migration(text).is_none());
        }
    }

    #[test]
    fn bounds_alias_expansion_by_bytes_as_well_as_nodes() {
        let text = format!("version: 1\nrecords:\n  fixture/provider:\n    kind: grant\n    payload: [&saved \"{}\", {}]\n", "x".repeat(65_536), vec!["*saved"; 200].join(", "));
        assert!(matches!(
            parse(&text),
            Err(RuntimeError::InvalidCredentials)
        ));
        let text = "version: 1\nrefs: &refs {APP_KEY: fixture, OTHER: untouched}\nrecords:\n  fixture/provider:\n    kind: grant\n    payload: *refs\n";
        // Editing an anchored reference must not silently change another credential record.
        let edited = set_reference(text, "APP_KEY", Some("changed"));
        assert!(edited.is_err());
    }

    #[test]
    fn admits_documents_like_the_current_provider() {
        let rows: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/rust-credentials-v1.json"
        ))
        .unwrap();
        for (index, row) in rows.as_array().unwrap().iter().enumerate() {
            let parsed = parse(row["text"].as_str().unwrap());
            assert_eq!(
                parsed.is_ok(),
                row["accepted"].as_bool().unwrap(),
                "credential case {index}"
            );
            if let Ok(file) = parsed {
                let root = file
                    .document()
                    .and_then(|doc| doc.as_mapping().map(|map| (doc, map)));
                let root = root
                    .map(|(doc, map)| {
                        mapping_json(&map, 0, &AnchorRegistry::from_document(&doc)).unwrap()
                    })
                    .unwrap_or_default();
                for key in ["refs", "records"] {
                    let actual = section(&root, key).unwrap().cloned().unwrap_or_default();
                    assert_eq!(
                        crate::wire::json_stringify(&Value::Object(actual)),
                        crate::wire::json_stringify(&row[key]),
                        "credential snapshot {index}"
                    );
                }
            }
        }
    }

    #[test]
    fn edits_only_the_requested_reference_and_preserves_other_credentials() {
        let text = "# fixture only\nversion: 1\nrefs:\n  APP_KEY: old # app\n  OTHER: 'unchanged' # keep\nrecords:\n  fixture/provider:\n    kind: grant\n    payload: {value: true}\n";
        let edited = set_reference(text, "APP_KEY", Some("new\nvalue")).unwrap();
        assert_eq!(
            read_reference(&edited, "APP_KEY").unwrap().as_deref(),
            Some("new\nvalue")
        );
        assert!(edited.starts_with("# fixture only\n"));
        assert!(edited.contains("  OTHER: 'unchanged' # keep\n"));
        assert!(edited.contains(
            "records:\n  fixture/provider:\n    kind: grant\n    payload: {value: true}\n"
        ));
        let removed = set_reference(&edited, "APP_KEY", None).unwrap();
        assert!(!removed.contains("APP_KEY"));
        assert!(removed.contains("OTHER"));
        assert!(set_reference("# empty\n", "APP_KEY", Some("fixture")).is_ok());
        if let Some(filename) = std::env::var_os("MCP_PROXY_CREDENTIAL_FIXTURE_OUTPUT") {
            use std::io::Write;
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(filename)
                .unwrap();
            // This test exports synthetic YAML only; installation keys are never accepted here.
            output
                .write_all(
                    serde_json::to_string(
                        &serde_json::json!({"edited": edited, "removed": removed}),
                    )
                    .unwrap()
                    .as_bytes(),
                )
                .unwrap();
        }
    }

    #[test]
    fn refuses_ambiguous_or_invalid_credentials_without_echoing_input() {
        for text in [
            "version: 2\n",
            "version: 1\nunknown: secret\n",
            "APP_KEY: old\n",
            "version: 1\nrefs: [secret]\n",
            "version: 1\nrefs: {APP_KEY: ''}\n",
            "version: 1\nrefs: {APP_KEY: 123}\n",
            "version: 1\nrefs: {APP_KEY: true}\n",
            "version: 1\nrefs: {APP_KEY: a, APP_KEY: b}\n",
            "version: 1\n---\nversion: 1\n",
            "version: 1\nrecords: {fixture/provider: {kind: unknown}}\n",
        ] {
            assert!(matches!(
                set_reference(text, "APP_KEY", Some("fixture")),
                Err(RuntimeError::InvalidCredentials)
            ));
        }
        assert!(set_reference("", "bad/name", Some("fixture")).is_err());
        assert!(set_reference("", "APP_KEY", Some("")).is_err());
        assert!(!RuntimeError::InvalidCredentials
            .to_string()
            .contains("secret"));
    }
}
