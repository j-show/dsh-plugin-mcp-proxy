//! Iterative JSON admission preserving JS UTF-16 strings without recursive stack growth.
use crate::RuntimeError;
use serde::{de::Visitor, Deserializer};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt::Write;

const PREFIX: &str = "\0mcp-rust-json:";
#[derive(Default)]
pub(crate) struct Strings {
    values: HashMap<String, Vec<u16>>,
    interned: HashMap<Vec<u16>, String>,
}
impl Strings {
    fn store_units(&mut self, units: Vec<u16>) -> String {
        if let Ok(text) = String::from_utf16(&units) {
            if !text.starts_with(PREFIX) {
                return text;
            }
        }
        if let Some(key) = self.interned.get(&units) {
            return key.clone();
        }
        let key = format!("{PREFIX}{}", self.values.len());
        self.values.insert(key.clone(), units.clone());
        self.interned.insert(units, key.clone());
        key
    }
    pub(crate) fn normalize_url(&mut self, text: &str) -> String {
        self.store_units(normalized_url_units(&self.units(text)))
    }
    fn store(&mut self, bytes: Vec<u8>) -> Result<String, RuntimeError> {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            if !text.starts_with(PREFIX) {
                return Ok(text.to_owned());
            }
        }
        let units = wtf16(&bytes)?;
        if let Some(key) = self.interned.get(&units) {
            return Ok(key.clone());
        }
        let key = format!("{PREFIX}{}", self.values.len());
        self.values.insert(key.clone(), units.clone());
        self.interned.insert(units, key.clone());
        Ok(key)
    }
    pub(crate) fn units(&self, text: &str) -> Vec<u16> {
        self.values
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.encode_utf16().collect())
    }
    pub(crate) fn lossy(&self, text: &str) -> String {
        String::from_utf16_lossy(&self.units(text))
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub(crate) fn is_encoded(&self, text: &str) -> bool {
        self.values.contains_key(text)
    }
    fn string(&self, text: &str, out: &mut String) {
        out.push('"');
        for ch in char::decode_utf16(self.units(text)) {
            match ch {
                Err(error) => {
                    write!(out, "\\u{:04x}", error.unpaired_surrogate()).expect("string write");
                }
                Ok('"') => out.push_str("\\\""),
                Ok('\\') => out.push_str("\\\\"),
                Ok('\n') => out.push_str("\\n"),
                Ok('\r') => out.push_str("\\r"),
                Ok('\t') => out.push_str("\\t"),
                Ok('\u{8}') => out.push_str("\\b"),
                Ok('\u{c}') => out.push_str("\\f"),
                Ok(ch) if ch < '\u{20}' => {
                    write!(out, "\\u{:04x}", ch as u32).expect("string write");
                }
                Ok(ch) => out.push(ch),
            }
        }
        out.push('"');
    }
    pub(crate) fn stringify(&self, value: &Value) -> String {
        enum Part<'a> {
            Value(&'a Value),
            Key(&'a str),
            Char(char),
        }
        let mut todo = vec![Part::Value(value)];
        let mut out = String::new();
        while let Some(part) = todo.pop() {
            match part {
                Part::Key(key) => self.string(key, &mut out),
                Part::Char(ch) => out.push(ch),
                Part::Value(Value::Object(map)) => {
                    let mut keys: Vec<_> = map.keys().collect();
                    keys.sort_by(|a, b| match (index(a), index(b)) {
                        (Some(a), Some(b)) => a.cmp(&b),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        _ => self.units(a).cmp(&self.units(b)),
                    });
                    todo.push(Part::Char('}'));
                    for (i, key) in keys.into_iter().enumerate().rev() {
                        todo.push(Part::Value(&map[key]));
                        todo.push(Part::Char(':'));
                        todo.push(Part::Key(key));
                        if i > 0 {
                            todo.push(Part::Char(','));
                        }
                    }
                    todo.push(Part::Char('{'));
                }
                Part::Value(Value::Array(values)) => {
                    todo.push(Part::Char(']'));
                    for (i, value) in values.iter().enumerate().rev() {
                        todo.push(Part::Value(value));
                        if i > 0 {
                            todo.push(Part::Char(','));
                        }
                    }
                    todo.push(Part::Char('['));
                }
                Part::Value(Value::String(s)) => self.string(s, &mut out),
                Part::Value(Value::Number(n)) => out.push_str(
                    ryu_js::Buffer::new().format_finite(n.as_f64().expect("finite JSON number")),
                ),
                Part::Value(value) => {
                    out.push_str(&serde_json::to_string(value).expect("JSON scalar"))
                }
            }
        }
        out
    }
}
fn index(key: &str) -> Option<u32> {
    key.parse::<u32>()
        .ok()
        .filter(|n| *n != u32::MAX && n.to_string() == key)
}

pub(crate) fn js_whitespace(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}
fn normalized_url_units(units: &[u16]) -> Vec<u16> {
    let start = units
        .iter()
        .position(|u| !js_whitespace(*u))
        .unwrap_or(units.len());
    let end = units
        .iter()
        .rposition(|u| !js_whitespace(*u))
        .map_or(start, |i| i + 1);
    units[start..end]
        .iter()
        .copied()
        .filter(|u| !matches!(u, 9 | 10 | 13))
        .collect()
}
/// z.url() normalizes with JS trim and removes embedded TAB/CR/LF before refinement.
pub(crate) fn normalize_url_text(text: &str) -> String {
    String::from_utf16(&normalized_url_units(
        &text.encode_utf16().collect::<Vec<_>>(),
    ))
    .expect("scalar input remains scalar")
}
fn wtf16(mut bytes: &[u8]) -> Result<Vec<u16>, RuntimeError> {
    let mut units = Vec::new();
    loop {
        match std::str::from_utf8(bytes) {
            Ok(s) => {
                units.extend(s.encode_utf16());
                return Ok(units);
            }
            Err(error) => {
                let n = error.valid_up_to();
                let valid =
                    std::str::from_utf8(&bytes[..n]).map_err(|_| RuntimeError::InvalidJson)?;
                units.extend(valid.encode_utf16());
                bytes = &bytes[n..];
                if bytes.len() < 3
                    || bytes[0] != 0xed
                    || !(0xa0..=0xbf).contains(&bytes[1])
                    || !(0x80..=0xbf).contains(&bytes[2])
                {
                    return Err(RuntimeError::InvalidJson);
                }
                units.push(
                    (((bytes[0] & 15) as u16) << 12)
                        | (((bytes[1] & 63) as u16) << 6)
                        | ((bytes[2] & 63) as u16),
                );
                bytes = &bytes[3..];
            }
        }
    }
}
struct Bytes;
impl<'de> Visitor<'de> for Bytes {
    type Value = Vec<u8>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON string")
    }
    fn visit_bytes<E: serde::de::Error>(self, b: &[u8]) -> Result<Vec<u8>, E> {
        Ok(b.to_vec())
    }
    fn visit_borrowed_bytes<E: serde::de::Error>(self, b: &'de [u8]) -> Result<Vec<u8>, E> {
        Ok(b.to_vec())
    }
}
pub(crate) fn drop_value(value: Value) {
    let mut todo = vec![value];
    while let Some(v) = todo.pop() {
        match v {
            Value::Array(a) => todo.extend(a),
            Value::Object(m) => todo.extend(m.into_values()),
            _ => {}
        }
    }
}
pub(crate) struct Json {
    pub(crate) value: Value,
    pub(crate) strings: Strings,
}
impl Drop for Json {
    fn drop(&mut self) {
        drop_value(std::mem::take(&mut self.value));
    }
}
struct Container {
    value: Value,
    state: u8,
    key: Option<String>,
}
impl Drop for Container {
    fn drop(&mut self) {
        drop_value(std::mem::take(&mut self.value));
    }
}
fn expects_value(stack: &[Container], root: &Option<Value>) -> bool {
    stack.last().map_or(root.is_none(), |c| match c.value {
        Value::Array(_) => c.state == 0 || c.state == 2,
        _ => c.state == 2,
    })
}
fn accept(
    stack: &mut [Container],
    root: &mut Option<Value>,
    value: Value,
) -> Result<(), RuntimeError> {
    if let Some(c) = stack.last_mut() {
        match &mut c.value {
            Value::Array(a) if c.state == 0 || c.state == 2 => {
                a.push(value);
                c.state = 1;
                Ok(())
            }
            Value::Object(m) if c.state == 2 => {
                if let Some(previous) = m.insert(c.key.take().expect("validated key"), value) {
                    drop_value(previous);
                }
                c.state = 3;
                Ok(())
            }
            _ => {
                drop_value(value);
                Err(RuntimeError::InvalidJson)
            }
        }
    } else if root.is_none() {
        *root = Some(value);
        Ok(())
    } else {
        drop_value(value);
        Err(RuntimeError::InvalidJson)
    }
}
/// Iterative parser: serde is used only for scalar tokens, including its lossless byte-string decoder.
pub(crate) fn parse(text: &str) -> Result<Json, RuntimeError> {
    let bytes = text.as_bytes();
    let mut pos = 0;
    let mut stack: Vec<Container> = Vec::new();
    let mut root = None;
    let mut strings = Strings::default();
    let parsed = (|| -> Result<(), RuntimeError> {
        while pos < bytes.len() {
            let ch = bytes[pos];
            if b" \r\n\t".contains(&ch) {
                pos += 1;
                continue;
            }
            match ch {
                b'{' | b'[' => {
                    if !expects_value(&stack, &root) {
                        return Err(RuntimeError::InvalidJson);
                    }
                    stack.push(Container {
                        value: if ch == b'{' {
                            Value::Object(Map::new())
                        } else {
                            Value::Array(Vec::new())
                        },
                        state: 0,
                        key: None,
                    });
                    pos += 1;
                }
                b'}' | b']' => {
                    let mut c = stack.pop().ok_or(RuntimeError::InvalidJson)?;
                    let valid = match &c.value {
                        Value::Object(_) => ch == b'}' && (c.state == 0 || c.state == 3),
                        _ => ch == b']' && (c.state == 0 || c.state == 1),
                    };
                    if !valid {
                        return Err(RuntimeError::InvalidJson);
                    }
                    let value = std::mem::take(&mut c.value);
                    accept(&mut stack, &mut root, value)?;
                    pos += 1;
                }
                b':' => {
                    let c = stack.last_mut().ok_or(RuntimeError::InvalidJson)?;
                    if !c.value.is_object() || c.state != 1 {
                        return Err(RuntimeError::InvalidJson);
                    }
                    c.state = 2;
                    pos += 1;
                }
                b',' => {
                    let c = stack.last_mut().ok_or(RuntimeError::InvalidJson)?;
                    match &c.value {
                        Value::Array(_) if c.state == 1 => c.state = 2,
                        Value::Object(_) if c.state == 3 => c.state = 4,
                        _ => return Err(RuntimeError::InvalidJson),
                    }
                    pos += 1;
                }
                b'"' => {
                    let start = pos;
                    pos += 1;
                    while pos < bytes.len() {
                        if bytes[pos] == b'\\' {
                            pos += 2;
                        } else if bytes[pos] == b'"' {
                            break;
                        } else {
                            pos += 1;
                        }
                    }
                    if pos >= bytes.len() {
                        return Err(RuntimeError::InvalidJson);
                    }
                    pos += 1;
                    let mut de = serde_json::Deserializer::from_str(&text[start..pos]);
                    let raw = de
                        .deserialize_bytes(Bytes)
                        .map_err(|_| RuntimeError::InvalidJson)?;
                    let s = strings.store(raw)?;
                    if let Some(c) = stack
                        .last_mut()
                        .filter(|c| c.value.is_object() && (c.state == 0 || c.state == 4))
                    {
                        c.key = Some(s);
                        c.state = 1;
                    } else {
                        accept(&mut stack, &mut root, Value::String(s))?;
                    }
                }
                _ => {
                    let start = pos;
                    while pos < bytes.len() && !b" \r\n\t,]}".contains(&bytes[pos]) {
                        pos += 1;
                    }
                    if start == pos {
                        return Err(RuntimeError::InvalidJson);
                    }
                    let mut value: Value =
                        serde_json::from_str(&text[start..pos]).map_err(|e| {
                            if e.is_data() {
                                RuntimeError::InvalidFrame
                            } else {
                                RuntimeError::InvalidJson
                            }
                        })?;
                    if value.is_array() || value.is_object() || value.is_string() {
                        return Err(RuntimeError::InvalidJson);
                    }
                    if let Value::Number(n) = &value {
                        let n = n
                            .as_f64()
                            .filter(|n| n.is_finite())
                            .ok_or(RuntimeError::InvalidFrame)?;
                        value = serde_json::from_str(ryu_js::Buffer::new().format_finite(n))
                            .map_err(|_| RuntimeError::InvalidJson)?;
                    }
                    accept(&mut stack, &mut root, value)?;
                }
            }
        }
        if !stack.is_empty() {
            return Err(RuntimeError::InvalidJson);
        }
        Ok(())
    })();
    if let Err(error) = parsed {
        if let Some(value) = root.take() {
            drop_value(value)
        }
        return Err(error);
    }
    Ok(Json {
        value: root.ok_or(RuntimeError::InvalidJson)?,
        strings,
    })
}
/// Match z.record/z.json's safe output construction, preserving strict-object unknown-key checks.
pub(crate) fn clean_records(value: &mut Value) {
    let mut todo = vec![value];
    while let Some(value) = todo.pop() {
        match value {
            Value::Object(m) => {
                if let Some(v) = m.remove("__proto__") {
                    drop_value(v)
                }
                todo.extend(m.values_mut());
            }
            Value::Array(a) => todo.extend(a.iter_mut()),
            _ => {}
        }
    }
}
