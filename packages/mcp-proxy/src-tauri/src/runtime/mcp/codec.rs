use crate::{json, RuntimeError};
use serde_json::Value;

pub struct Document(json::Json);
impl Document {
    pub fn parse(text: &str, limit: usize) -> Result<Self, RuntimeError> {
        if text.len() > limit {
            return Err(RuntimeError::TooLarge);
        }
        json::parse(text).map(Self)
    }
    pub fn raw(&self) -> String {
        self.0.strings.stringify(&self.0.value)
    }
    pub fn field(&self, key: &str) -> Option<String> {
        self.0.value.get(key).map(|v| self.0.strings.stringify(v))
    }
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0
            .value
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !self.0.strings.is_encoded(s))
    }
    pub fn value(&self) -> &Value {
        &self.0.value
    }
    pub(super) fn units(&self, text: &str) -> Vec<u16> {
        self.0.strings.units(text)
    }
    pub(super) fn header_path(&self, path: &[Vec<u16>]) -> Option<String> {
        let mut value = self.value();
        for key in path {
            value = value
                .as_object()?
                .iter()
                .find(|(name, _)| self.units(name) == *key)?
                .1;
        }
        match value {
            Value::String(text) => Some(self.0.strings.lossy(text)),
            Value::Bool(value) => Some(value.to_string()),
            Value::Number(number) => {
                let value = number.as_f64()?;
                if !value.is_finite() || (value.fract() == 0.0 && value.abs() > 9007199254740991.0)
                {
                    None
                } else {
                    Some(ryu_js::Buffer::new().format(value).to_owned())
                }
            }
            _ => None,
        }
    }
    pub fn clean_records(mut self) -> Self {
        json::clean_records(&mut self.0.value);
        self
    }
    /// HTTP header codec only: the SDK's TextEncoder replaces unpaired UTF-16 units.
    pub fn header_text(&self, key: &str) -> Option<String> {
        self.0
            .value
            .get(key)
            .and_then(Value::as_str)
            .map(|s| self.0.strings.lossy(s))
    }
    pub fn elements(&self) -> Vec<String> {
        self.0
            .value
            .as_array()
            .map(|a| a.iter().map(|v| self.0.strings.stringify(v)).collect())
            .unwrap_or_default()
    }
    pub fn properties(&self) -> Vec<(String, String)> {
        self.0
            .value
            .as_object()
            .map(|a| {
                a.iter()
                    .map(|(k, v)| {
                        (
                            self.0.strings.stringify(&Value::String(k.clone())),
                            self.0.strings.stringify(v),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn set(&self, key: &str, raw: &str) -> Result<Self, RuntimeError> {
        let mut properties = self.properties();
        if !self.0.value.is_object() {
            return Err(RuntimeError::Downstream);
        }
        let encoded = serde_json::to_string(key).map_err(|_| RuntimeError::Downstream)?;
        properties.retain(|(k, _)| *k != encoded);
        properties.push((encoded, raw.into()));
        Self::parse(
            &format!(
                "{{{}}}",
                properties
                    .into_iter()
                    .map(|(k, v)| format!("{k}:{v}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            usize::MAX,
        )
    }
}

#[derive(Default)]
pub struct Events {
    bytes: Vec<u8>,
    event: String,
    data: Vec<String>,
    size: usize,
    skip_lf: bool,
    started: bool,
    pub last_id: Option<String>,
    pub retry: Option<u64>,
}
impl Events {
    pub fn push(
        &mut self,
        bytes: &[u8],
        limit: usize,
    ) -> Result<Vec<(String, String)>, RuntimeError> {
        let mut events = Vec::new();
        for byte in bytes {
            if self.skip_lf {
                self.skip_lf = false;
                if *byte == b'\n' {
                    continue;
                }
            }
            self.size += 1;
            if self.size > limit {
                return Err(RuntimeError::TooLarge);
            }
            if ![b'\r', b'\n'].contains(byte) {
                self.bytes.push(*byte);
                continue;
            }
            self.skip_lf = *byte == b'\r';
            let line = std::str::from_utf8(&self.bytes).map_err(|_| RuntimeError::Downstream)?;
            let line = if !self.started {
                self.started = true;
                line.strip_prefix('\u{feff}').unwrap_or(line)
            } else {
                line
            };
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push((
                        if self.event.is_empty() {
                            "message".into()
                        } else {
                            std::mem::take(&mut self.event)
                        },
                        self.data.join("\n"),
                    ));
                }
                self.data.clear();
                self.event.clear();
                self.size = 0;
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line, ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" => self.event = value.into(),
                    "data" => self.data.push(value.into()),
                    "id" if !value.contains('\0') => self.last_id = Some(value.into()),
                    "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                        self.retry = value.parse().ok()
                    }
                    _ => {}
                }
            }
            self.bytes.clear();
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sse_survives_split_utf8_crlf_multiline_and_bounds_unfinished_events() {
        let bytes =
            "event: message\r\ndata: {\"text\":\"中文\",\r\ndata: \"n\":1}\r\n\r\n".as_bytes();
        let mut events = Events::default();
        let mut all = Vec::new();
        for byte in bytes {
            all.extend(events.push(&[*byte], 1024).unwrap());
        }
        assert_eq!(
            all,
            vec![("message".into(), "{\"text\":\"中文\",\n\"n\":1}".into())]
        );
        assert!(events.push(&vec![b'a'; 1025], 1024).is_err());
    }
    #[test]
    fn rpc_payload_fields_keep_unpaired_utf16_and_reserved_marker_strings() {
        let doc = Document::parse(r#"{"jsonrpc":"2.0","id":0,"result":{"text":"\ud800","other":"\u0000mcp-rust-json:0"}}"#, 1024).unwrap();
        assert_eq!(doc.field("id").as_deref(), Some("0"));
        let child = Document::parse(&doc.field("result").unwrap(), 1024).unwrap();
        let changed = child.set("service", "\"fixture\"").unwrap();
        assert!(changed.raw().contains(r#""text":"\ud800""#));
        assert!(changed.raw().contains(r#""other":"\u0000mcp-rust-json:0""#));
    }
}
