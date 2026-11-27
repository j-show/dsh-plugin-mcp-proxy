use super::*;
use serde_json::{json, Value};
use std::{fs, time::Duration};
const ID: &str = "dsh-mcp-proxy.desktop";
const SCHEME: &str = "x-scheme-handler/mcp-proxy";
#[cfg(target_os = "linux")]
pub(super) fn install(options: &Options, exe: &Path, remove: bool) -> Result<(), RuntimeError> {
    let home = dirs::home_dir().ok_or(RuntimeError::InvalidSettings)?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or(home.join(".local/share"));
    install_at(options, exe, &home, &data, remove, execute)
}
fn argument(value: &str) -> String {
    let mut quoted = String::new();
    for c in value.chars() {
        if c == '%' {
            quoted.push_str("%%");
        } else {
            if matches!(c, '\\' | '"' | '`' | '$') {
                quoted.push('\\');
            }
            quoted.push(c);
        }
    }
    format!("\"{}\"", quoted.replace('\\', "\\\\"))
}
fn install_at(
    options: &Options,
    exe: &Path,
    home: &Path,
    data: &Path,
    remove: bool,
    mut run: impl FnMut(&str, &[&str]) -> Result<String, RuntimeError>,
) -> Result<(), RuntimeError> {
    let dsh = options.legacy_home()?;
    let profile = dsh.join("profiles/mcp-proxy");
    for path in [exe, home, data, &options.settings, &profile, &dsh] {
        if !path.is_absolute()
            || path
                .to_str()
                .is_none_or(|v| v.chars().any(|c| c < ' ' || c == '\u{7f}'))
        {
            return Err(RuntimeError::InvalidSettings);
        }
    }
    let owner = digest(
        serde_json::to_vec(&json!([profile, data])).map_err(|_| RuntimeError::InvalidSettings)?,
    );
    let receipt = home.join(".local/state/dsh-mcp-proxy/uri.json");
    let launcher = data.join("applications").join(ID);
    let wait = Duration::from_secs(30);
    if remove
        && matches!(fs::symlink_metadata(&receipt),Err(error)if error.kind()==std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    crate::storage::transaction(&receipt, wait, |file| {
        let previous: Option<Value> = file
            .read()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|_| RuntimeError::StorageConflict)?;
        if let Some(value) = &previous {
            if value["version"] != 1
                || value["owner"] != owner
                || !value["digest"].as_str().is_some_and(hex)
                || value
                    .get("previousDigest")
                    .is_some_and(|v| !v.as_str().is_some_and(hex))
            {
                return Err(RuntimeError::StorageConflict);
            }
        }
        let existing = public_file(&launcher)?;
        let current = existing.as_ref().map(digest);
        if let Some(hash) = &current {
            if previous
                .as_ref()
                .is_none_or(|v| v["digest"] != *hash && v["previousDigest"] != *hash)
            {
                return Err(RuntimeError::StorageConflict);
            }
        }
        if remove {
            if previous.is_none() {
                return Ok(());
            }
            if existing.is_some() {
                crate::storage::transaction(&launcher, wait, |file| file.remove())?;
            }
            return file.remove();
        }
        let selected = run("xdg-mime", &["query", "default", SCHEME])?;
        if !selected.trim().is_empty() && selected.trim() != ID {
            return Err(RuntimeError::StorageConflict);
        }
        let command = [
            argument("/usr/bin/env"),
            argument(&format!("DSH_HOME={}", dsh.display())),
            argument(exe.to_str().unwrap()),
            "--config".into(),
            argument(options.settings.to_str().unwrap()),
            "%u".into(),
        ]
        .join(" ");
        let text=format!("[Desktop Entry]\nType=Application\nName=mcp-proxy\nNoDisplay=true\nTerminal=false\nExec={command}\nMimeType={SCHEME};\n");
        let mut value = json!({"version":1,"owner":owner,"digest":digest(&text)});
        if let Some(current) = current {
            if value["digest"] != current {
                value["previousDigest"] = json!(current);
            }
        }
        file.write(&serde_json::to_vec(&value).map_err(|_| RuntimeError::InvalidFrame)?)?;
        crate::storage::update_file(&launcher, wait, |_| Ok(((), Some(text.into_bytes()))))?;
        run("xdg-mime", &["default", ID, SCHEME])?;
        value.as_object_mut().unwrap().remove("previousDigest");
        file.write(&serde_json::to_vec(&value).map_err(|_| RuntimeError::InvalidFrame)?)
    })
}
fn hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_registration_preserves_unknown_handlers_and_owned_file_digests() {
        let fixture = crate::storage::tests::Fixture::new();
        let home = fixture.path();
        let options = Options {
            legacy_home: None,
            settings: home.join("s.json"),
            data: home.join("data"),
            workspace: home.join("workspace"),
            resources: None,
            cwd: home.into(),
        };
        let exe = home.join("app with % ' spaces");
        assert_eq!(
            install_at(&options, &exe, home, home, false, |_, _| Ok(
                "other.desktop".into()
            )),
            Err(RuntimeError::StorageConflict)
        );
        let launcher = home.join("applications/dsh-mcp-proxy.desktop");
        assert!(!launcher.exists());
        install_at(&options, &exe, home, home, false, |_, args| {
            if args[0] == "query" {
                Ok(String::new())
            } else {
                assert!(launcher.is_file());
                assert!(home.join(".local/state/dsh-mcp-proxy/uri.json").is_file());
                Ok(String::new())
            }
        })
        .unwrap();
        let bytes = std::fs::read(&launcher).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("%%"));
        std::fs::write(&launcher, b"someone changed this").unwrap();
        assert_eq!(
            install_at(&options, &exe, home, home, true, |_, _| panic!(
                "no OS mutation"
            )),
            Err(RuntimeError::StorageConflict)
        );
        std::fs::write(&launcher, bytes).unwrap();
        install_at(&options, &exe, home, home, true, |_, _| {
            panic!("uninstall only removes owned files")
        })
        .unwrap();
        assert!(!launcher.exists());
    }
}
