//! Package-native development is opt-in, loopback-only and uses the prepared private profile.
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub fn enabled(config: &tauri::Config) -> bool {
    cfg!(debug_assertions)
        && config.plugins.0.contains_key("mcpProxyDevelopment")
        && config.build.dev_url.as_ref().is_some_and(loopback)
}
fn loopback(url: &tauri::Url) -> bool {
    url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port() == Some(1420)
        && url.username().is_empty()
        && url.password().is_none()
}
pub fn allowed(url: &tauri::Url, development: bool) -> bool {
    development && loopback(url)
}

fn environment(value: &Value) -> Result<Vec<(String, String)>, String> {
    let env = value["environment"]
        .as_object()
        .ok_or("Missing development environment")?;
    let base = env
        .get("MCP_PROXY_DEVELOPMENT_ROOT")
        .and_then(Value::as_str)
        .ok_or("Missing private development root")?;
    let root = PathBuf::from(base);
    if !root.is_absolute()
        || root
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        || !(root.ends_with(".local/dev") || root.ends_with(".local/dev/tauri"))
    {
        return Err("Invalid private development root".into());
    }
    let fields = [
        ("DSH_HOME", "client-home"),
        ("LOCALAPPDATA", "local-app-data"),
        ("NODE_EXTRA_CA_CERTS", "tls/ca.pem"),
        ("MCP_PROXY_INVOKING_CWD", "workspace"),
        ("MCP_PROXY_DEV_SETTINGS", "settings.json"),
        ("HOME", "os-home"),
        ("USERPROFILE", "os-home"),
        ("XDG_DATA_HOME", "local-app-data"),
    ];
    if env.len() != fields.len() + 2 {
        return Err("Unsupported development environment fields".into());
    }
    let mut result = vec![("MCP_PROXY_DEVELOPMENT_ROOT".into(), base.into())];
    for (key, suffix) in fields {
        let text = env
            .get(key)
            .and_then(Value::as_str)
            .ok_or("Missing private development path")?;
        let expected = if key == "NODE_EXTRA_CA_CERTS" && root.ends_with("dev/tauri") {
            root.parent().ok_or("Missing dev parent")?.join(suffix)
        } else {
            root.join(suffix)
        };
        if std::path::Path::new(text) != expected {
            return Err("Development path escaped private profile".into());
        }
        result.push((key.into(), text.into()));
    }
    let resources = env
        .get("MCP_PROXY_DEV_RESOURCES")
        .and_then(Value::as_str)
        .ok_or("Missing development resources")?;
    let resources_path = PathBuf::from(resources);
    if !resources_path.starts_with(&root)
        || resources_path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("Development resources escaped private root".into());
    }
    result.push(("MCP_PROXY_DEV_RESOURCES".into(), resources.into()));
    Ok(result)
}
fn check_private_state(repository: &Path, env: &[(String, String)]) -> Result<(), String> {
    let repository =
        dunce::canonicalize(repository).map_err(|_| "Cannot resolve development checkout")?;
    let dev = repository.join(".local/dev");
    let root = if dev.join("tauri/owner.json").exists() {
        dev.join("tauri")
    } else {
        dev.clone()
    };

    for (name, raw) in env {
        let path = Path::new(raw);
        if name == "MCP_PROXY_DEVELOPMENT_ROOT" && path != root {
            return Err("Development configuration belongs to another checkout".into());
        }
        // All supplied paths are derived from this checkout and must still resolve there.
        let file = matches!(
            name.as_str(),
            "MCP_PROXY_DEV_SETTINGS" | "NODE_EXTRA_CA_CERTS"
        );
        if dunce::canonicalize(path).as_deref().ok() != Some(path)
            || !fs::symlink_metadata(path).is_ok_and(|meta| {
                if file {
                    meta.is_file()
                } else {
                    meta.is_dir()
                }
            })
        {
            return Err(format!(
                "Missing or linked development path ({name}). Check pnpm init:local dev."
            ));
        }
    }
    for dir in [&dev, &root] {
        let marker = dir.join("owner.json");
        if !fs::symlink_metadata(&marker).is_ok_and(|s| s.is_file()) {
            return Err("Missing or linked development owner.json".into());
        }
        let bytes = mcp_proxy_runtime::files::read(&marker, 65536)
            .map_err(|_| "Unreadable development owner.json")?;
        let marker = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        let owned = marker["repository"]
            .as_str()
            .map(Path::new)
            .is_some_and(|recorded| {
                recorded == repository || recorded.join("packages/mcp-proxy") == repository
            });
        if marker["version"] != 1 || !owned {
            return Err("Development directory is not owned by this checkout".into());
        }
    }
    Ok(())
}

/// Inspect the fixed endpoint without dispatching a command or stopping its owner.
pub fn service_idle(address: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
        let name: Vec<u16> = address.encode_utf16().chain(Some(0)).collect();
        if unsafe { WaitNamedPipeW(name.as_ptr(), 1) } == 0
            && std::io::Error::last_os_error().raw_os_error() == Some(2)
        {
            return Ok(());
        }
    }
    #[cfg(unix)]
    {
        use std::{io::ErrorKind, time::Duration};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Cannot inspect development service slot")?;
        let probe = runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(2),
                tokio::net::UnixStream::connect(address),
            )
            .await
        });
        if matches!(probe,Ok(Err(error)) if matches!(error.kind(),ErrorKind::NotFound|ErrorKind::ConnectionRefused))
        {
            return Ok(());
        }
    }
    Err("Development requires an unused machine service slot".into())
}
/// Called before Tauri creates its event loop/worker threads; recovery inherits the same identity.
pub fn configure(config: &tauri::Config) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Ok(());
    }
    if config.build.dev_url.is_some() && !config.plugins.0.contains_key("mcpProxyDevelopment") {
        return Err("Run pnpm init:local dev, then pnpm dev".into());
    }
    if let Some(value) = config.plugins.0.get("mcpProxyDevelopment") {
        if !enabled(config) {
            return Err("Invalid development frontend origin".into());
        }
        let prepared = environment(value)?;
        let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("Invalid checkout path")?;
        check_private_state(repository, &prepared)?;
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("DSH_")
                || name.starts_with("MCP_PROXY_")
                || name == "ELECTRON_RUN_AS_NODE"
            {
                std::env::remove_var(key);
            }
        }
        for (key, value) in prepared {
            std::env::set_var(key, value);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn refuses_foreign_owner_before_applying_the_private_environment() {
        let local = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".local");
        fs::create_dir_all(&local).unwrap();
        assert!(fs::symlink_metadata(&local).unwrap().is_dir());
        let acceptance = local.join("acceptance");
        fs::create_dir_all(&acceptance).unwrap();
        assert!(fs::symlink_metadata(&acceptance).unwrap().is_dir());
        let fixture = acceptance.join("test-dev-owner");
        fs::create_dir(&fixture).unwrap();
        let repository = dunce::canonicalize(&fixture).unwrap();
        let base = repository.join(".local/dev");
        let root = base.join("tauri");
        fs::create_dir_all(&root).unwrap();
        let env = vec![(
            "MCP_PROXY_DEVELOPMENT_ROOT".into(),
            root.to_str().unwrap().into(),
        )];
        let owner = json!({"version":1,"repository":repository}).to_string();
        for dir in [&base, &root] {
            fs::write(dir.join("owner.json"), &owner).unwrap();
        }
        assert!(check_private_state(&repository, &env).is_ok());
        fs::write(root.join("owner.json"), b"{}").unwrap();
        assert!(check_private_state(&repository, &env).is_err());
        fs::remove_dir_all(fixture).unwrap();
    }
    #[test]
    fn probe_refuses_an_occupied_development_endpoint() {
        #[cfg(windows)]
        let address = format!(r"\\.\pipe\mcp-proxy-test-idle-{}", std::process::id());
        #[cfg(unix)]
        let address = format!("/tmp/mcp-proxy-test-idle-{}.sock", std::process::id());
        assert!(service_idle(&address).is_ok());
        #[cfg(windows)]
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        #[cfg(windows)]
        let listener = rt
            .block_on(async {
                tokio::net::windows::named_pipe::ServerOptions::new()
                    .first_pipe_instance(true)
                    .create(&address)
            })
            .unwrap();
        #[cfg(unix)]
        let listener = std::os::unix::net::UnixListener::bind(&address).unwrap();
        assert!(service_idle(&address).is_err());
        drop(listener);
        #[cfg(unix)]
        fs::remove_file(&address).unwrap();
    }
    #[test]
    fn developer_navigation_requires_opt_in_and_the_exact_loopback_origin() {
        let valid = tauri::Url::parse("http://127.0.0.1:1420/index.html").unwrap();
        assert!(allowed(&valid, true));
        assert!(!allowed(&valid, false));
        for value in [
            "http://localhost:1420",
            "http://127.0.0.1:1421",
            "https://127.0.0.1:1420",
            "http://user@127.0.0.1:1420",
            "file:///tmp/index.html",
        ] {
            assert!(!allowed(&tauri::Url::parse(value).unwrap(), true));
        }
    }
    #[test]
    fn prepared_environment_cannot_select_a_personal_profile() {
        let root = std::env::temp_dir().join("project/.local/dev/tauri");
        let mut env = serde_json::Map::new();
        for (key, suffix) in [
            ("DSH_HOME", "client-home"),
            ("LOCALAPPDATA", "local-app-data"),
            ("NODE_EXTRA_CA_CERTS", "tls/ca.pem"),
            ("MCP_PROXY_INVOKING_CWD", "workspace"),
            ("MCP_PROXY_DEV_SETTINGS", "settings.json"),
            ("MCP_PROXY_DEV_RESOURCES", "desktop/resources"),
            ("HOME", "os-home"),
            ("USERPROFILE", "os-home"),
            ("XDG_DATA_HOME", "local-app-data"),
        ] {
            env.insert(
                key.into(),
                json!(
                    if key == "NODE_EXTRA_CA_CERTS" && root.ends_with("dev/tauri") {
                        root.parent().unwrap().join(suffix)
                    } else {
                        root.join(suffix)
                    }
                ),
            );
        }
        env.insert("MCP_PROXY_DEVELOPMENT_ROOT".into(), json!(root));
        let mut value = json!({"environment":env});
        assert!(environment(&value).is_ok());
        let original = value.clone();
        value["environment"]["DSH_HOME"] = json!(std::env::temp_dir().join("personal"));
        assert!(environment(&value).is_err());
        let mut value = original;
        value["environment"]["MCP_PROXY_DEV_RESOURCES"] = json!(root.join("../outside"));
        assert!(environment(&value).is_err());
    }
}
