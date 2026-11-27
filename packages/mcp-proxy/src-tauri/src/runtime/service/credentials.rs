use crate::{identity::InstallationIdentity, stores::CredentialStore, RuntimeError};
use std::{io::Read, path::PathBuf, sync::Arc};

pub(super) struct Credentials {
    pub store: CredentialStore,
    pub fallback: Vec<PathBuf>,
}
impl Credentials {
    pub fn resolve(&self, name: &str) -> Result<Option<String>, RuntimeError> {
        if let Ok(value) = std::env::var(name) {
            if !value.is_empty() {
                return Ok(Some(value));
            }
        }
        if let Some(value) = self.store.get(name)? {
            return Ok(Some(value));
        }
        for file in &self.fallback {
            let mut input = String::new();
            let handle = match std::fs::File::open(file) {
                Ok(handle) => handle,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(RuntimeError::InvalidCredentials),
            };
            if !handle
                .metadata()
                .map_err(|_| RuntimeError::InvalidCredentials)?
                .is_file()
            {
                return Err(RuntimeError::InvalidCredentials);
            }
            handle
                .take(1048577)
                .read_to_string(&mut input)
                .map_err(|_| RuntimeError::InvalidCredentials)?;
            if input.len() > 1048576 {
                return Err(RuntimeError::InvalidCredentials);
            }
            if let Some(value) = dotenv(&input, name) {
                if !value.is_empty() {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }
    pub fn identity(
        &self,
        name: &str,
        generate: bool,
    ) -> Result<Arc<InstallationIdentity>, RuntimeError> {
        if let Some(value) = self.resolve(name)? {
            return InstallationIdentity::restore(&value).map(Arc::new);
        }
        if !generate {
            return Err(RuntimeError::Unavailable);
        }
        self.store.identity(name).map(Arc::new)
    }
}
fn dotenv(text: &str, name: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut found = None;
    while let Some(line) = lines.next() {
        let line = line
            .trim_start()
            .strip_prefix("export ")
            .unwrap_or(line.trim_start());
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let raw = raw.trim();
        let value = if let Some(quote) = raw
            .chars()
            .next()
            .filter(|ch| ['\'', '"', '`'].contains(ch))
        {
            let mut value = raw[quote.len_utf8()..].to_owned();
            loop {
                let mut escaped = false;
                let end = value.char_indices().find_map(|(i, ch)| {
                    if ch == quote && !escaped {
                        return Some(i);
                    }
                    escaped = ch == '\\' && !escaped;
                    None
                });
                if let Some(end) = end {
                    value.truncate(end);
                    break;
                }
                let Some(next) = lines.next() else {
                    break;
                };
                value.push('\n');
                value.push_str(next);
            }
            if quote == '"' {
                value.replace("\\n", "\n").replace("\\r", "\r")
            } else {
                value
            }
        } else {
            raw.split('#').next().unwrap_or("").trim_end().to_owned()
        };
        if key.trim() == name {
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dotenv_fallback_keeps_literal_values_and_quoted_multiline() {
        assert_eq!(
            dotenv("OTHER=unused\nexport APP='literal$KEY' # comment\n", "APP").as_deref(),
            Some("literal$KEY")
        );
        assert_eq!(
            dotenv(
                "OTHER='\nAPP=not-an-entry\n'\nAPP=\"first\\nsecond\"\n",
                "APP"
            )
            .as_deref(),
            Some("first\nsecond")
        );
    }
}
