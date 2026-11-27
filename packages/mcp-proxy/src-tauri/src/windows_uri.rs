//! Receipt-bound activation and owned HKCU registration. Never evaluates URI text as commands.
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
    },
    System::{
        Registry::*,
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    version: u32,
    desktop_build: Option<String>,
    node: PathBuf,
    associate_args: String,
    home: PathBuf,
    registry_key: Option<String>,
    owner: Option<String>,
    previous_launcher: Option<String>,
    #[serde(default)]
    install_timeout_ms: u32,
    #[serde(default)]
    desktop: bool,
    local_app_data: Option<PathBuf>,
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn helper_name(value: &str) -> bool {
    value
        .strip_prefix("mcp-proxy-")
        .and_then(|v| v.strip_suffix(".exe"))
        .is_some_and(|v| hex(v, 12))
}
fn canonical(path: &Path) -> Result<PathBuf, i32> {
    fs::canonicalize(path)
        .map(|v| dunce::simplified(&v).to_owned())
        .map_err(|_| 1)
}
fn trace(stage: &str) {
    // Fixed classifications only: no URI, ticket, receipt data or error paths.
    let result = || -> std::io::Result<()> {
        let exe = fs::canonicalize(std::env::current_exe()?)?;
        let parent = exe.parent().ok_or(std::io::ErrorKind::NotFound)?;
        if parent.file_name().is_none_or(|name| name != "mcp-proxy-os") {
            return Ok(());
        }
        let log = exe.with_extension("activation.log");
        if let Ok(meta) = fs::symlink_metadata(&log) {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 || meta.len() >= 65536 {
                return Ok(());
            }
        }
        writeln!(
            OpenOptions::new().append(true).create(true).open(log)?,
            "{stage}"
        )
    };
    let _ = result(); // Diagnostics must never block activation.
}
fn association(value: &str) -> bool {
    if value.len() > 4096
        || value
            .chars()
            .any(|c| c <= ' ' || c == '\u{7f}' || c == '"' || c == '#')
    {
        return false;
    }
    let (path, query) = value
        .split_once('?')
        .map_or((value, None), |(p, q)| (p, Some(q)));
    let Some(ticket) = path.strip_prefix("mcp-proxy://associate/") else {
        return false;
    };
    if ticket.len() != 43
        || !ticket
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        trace("uri-path-length-invalid");
        return false;
    }
    let Some(query) = query else { return true };
    if query.split('&').count() != 2 {
        return false;
    }
    let Ok(url) = url::Url::parse(&format!("https://localhost/?{query}")) else {
        return false;
    };
    let mut version = false;
    let mut origin = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "v" if !version && value == "2" => version = true,
            "origin" if !origin => {
                let Ok(server) = url::Url::parse(&value) else {
                    return false;
                };
                if server.scheme() != "https"
                    || server.host_str().is_none()
                    || !server.username().is_empty()
                    || server.password().is_some()
                    || server.query().is_some()
                    || server.fragment().is_some()
                    || server.origin().ascii_serialization() != value
                {
                    return false;
                }
                origin = true;
            }
            _ => return false,
        }
    }
    version && origin
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn open(root: HKEY, name: &str) -> Result<Option<Key>, i32> {
    let mut key = std::ptr::null_mut();
    match unsafe { RegOpenKeyExW(root, wide(name).as_ptr(), 0, KEY_READ, &mut key) } {
        ERROR_SUCCESS => Ok(Some(Key(key))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        _ => Err(1),
    }
}
fn create(root: HKEY, name: &str) -> Result<Key, i32> {
    let mut key = std::ptr::null_mut();
    let result = unsafe {
        RegCreateKeyExW(
            root,
            wide(name).as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_READ | KEY_WRITE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if result != ERROR_SUCCESS {
        return Err(1);
    }
    Ok(Key(key))
}
fn get(key: &Key, name: &str) -> Result<Option<String>, i32> {
    let mut bytes = 0;
    let name = wide(name);
    let result = unsafe {
        RegGetValueW(
            key.0,
            std::ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if result != ERROR_SUCCESS || bytes > 65536 {
        return Err(1);
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    let result = unsafe {
        RegGetValueW(
            key.0,
            std::ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(1);
    }
    buffer.truncate(bytes as usize / 2);
    if buffer.last() == Some(&0) {
        buffer.pop();
    }
    String::from_utf16(&buffer).map(Some).map_err(|_| 1)
}
fn set(key: &Key, name: &str, value: &str) -> Result<(), i32> {
    let value = wide(value);
    let result = unsafe {
        RegSetValueExW(
            key.0,
            wide(name).as_ptr(),
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    if result == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(1)
    }
}
struct InstallerMutex(HANDLE);
impl Drop for InstallerMutex {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}
fn lock(timeout: u32) -> Result<InstallerMutex, i32> {
    let handle = unsafe {
        CreateMutexW(
            std::ptr::null(),
            0,
            wide("Global\\dsh-mcp-proxy-installer").as_ptr(),
        )
    };
    if handle.is_null() {
        return Err(1);
    }
    match unsafe { WaitForSingleObject(handle, timeout) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(InstallerMutex(handle)),
        _ => {
            unsafe {
                CloseHandle(handle);
            }
            Err(1)
        }
    }
}
fn registration(settings: &Settings, exe: &Path, remove: bool) -> Result<(), i32> {
    let name = settings.registry_key.as_deref().ok_or(1)?;
    let owner = settings.owner.as_deref().ok_or(1)?;
    if name.len() < 10
        || !name.to_ascii_lowercase().starts_with("software\\")
        || name.contains('\0')
        || !hex(owner, 64)
        || settings.install_timeout_ms == 0
    {
        return Err(1);
    }
    let command = format!("\"{}\" \"%1\"", exe.display());
    let previous = match settings.previous_launcher.as_deref() {
        None => None,
        Some(name) if helper_name(name) => Some(format!(
            "\"{}\" \"%1\"",
            exe.parent().ok_or(1)?.join(name).display()
        )),
        _ => return Err(1),
    };
    let _lock = lock(settings.install_timeout_ms)?;
    if let Some(key) = open(HKEY_CURRENT_USER, name)? {
        if get(&key, "McpProxyOwner")?.as_deref() != Some(owner) {
            return Err(2);
        }
        if let Some(open) = open(key.0, "shell\\open\\command")? {
            if let Some(current) = get(&open, "")? {
                if current != command && Some(&current) != previous.as_ref() {
                    return Err(2);
                }
            }
        }
    } else if remove {
        return Ok(());
    }
    if remove {
        if unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(name).as_ptr()) } != ERROR_SUCCESS {
            return Err(1);
        }
    } else {
        let key = create(HKEY_CURRENT_USER, name)?;
        set(&key, "McpProxyOwner", owner)?;
        set(&key, "", "URL:mcp-proxy")?;
        set(&key, "URL Protocol", "")?;
        set(&create(key.0, "shell\\open\\command")?, "", &command)?;
    }
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
    Ok(())
}

fn forward(settings: &Settings, uri: &str) -> Option<i32> {
    if settings.install_timeout_ms == 0 {
        return Some(4);
    }
    let Some(config) = settings
        .associate_args
        .strip_prefix("\"--config\" \"")
        .or_else(|| settings.associate_args.strip_prefix("--config \""))
        .and_then(|value| value.strip_suffix('"'))
    else {
        return Some(4);
    };
    if config.contains('"') || !Path::new(config).is_absolute() {
        return Some(4);
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Some(4);
    };
    let Ok(cwd) = std::env::current_dir() else {
        return Some(4);
    };
    let options = mcp_proxy_runtime::service::Options {
        legacy_home: None,
        settings: config.into(),
        data: PathBuf::new(),
        workspace: PathBuf::new(),
        resources: None,
        cwd,
    };
    let status = runtime.block_on(mcp_proxy_runtime::host::status_for_build(
        &options,
        &settings.node,
        None,
        settings
            .desktop_build
            .as_deref()
            .unwrap_or_else(|| mcp_proxy_runtime::service::runner::build_tag()),
    ));
    let (identity, ready) = match status {
        Ok(status) => status,
        Err(_) => {
            use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
            let absent =
                unsafe { WaitNamedPipeW(wide(mcp_proxy_runtime::control::address()).as_ptr(), 1) }
                    == 0
                    && std::io::Error::last_os_error().raw_os_error() == Some(2);
            trace("control-unavailable");
            return if absent { None } else { Some(4) };
        }
    };
    if !ready {
        return None;
    }
    let frame = format!("MANAGE {}\n", json!({"kind":"activate","uri":uri}));
    let accepted = runtime
        .block_on(mcp_proxy_runtime::control::exchange(
            mcp_proxy_runtime::control::address(),
            &frame,
            1048576,
            Duration::from_millis(settings.install_timeout_ms.into()),
            &settings.node,
            Some(&identity),
        ))
        .ok()
        .and_then(|(reply, _)| serde_json::from_str::<Value>(&reply).ok())
        .is_some_and(|reply| reply["ok"] == true && reply["value"]["ok"] == true);
    trace(if accepted {
        "activation-forwarded"
    } else {
        "activation-rejected"
    });
    Some(if accepted { 0 } else { 4 })
}
fn activate(settings: &Settings, uri: &str) -> Result<i32, i32> {
    if !settings.desktop {
        return Err(1);
    }
    if let Some(code) = forward(settings, uri) {
        return Ok(code);
    }
    if !settings.node.is_absolute() || !settings.node.is_file() || !settings.home.is_dir() {
        return Err(1);
    }
    let mut command = Command::new(&settings.node);
    // associateArgs is trusted receipt metadata, never assembled from URI parameters.
    command
        .raw_arg(&settings.associate_args)
        .arg(uri)
        .current_dir(&settings.home)
        .env("DSH_HOME", &settings.home)
        .env_remove("CHROME_CRASHPAD_PIPE_NAME")
        .env_remove("CHROME_CRASHPAD_SERVER_URL")
        .creation_flags(0x08000000);
    if let Some(path) = &settings.local_app_data {
        if !path.is_absolute() {
            return Err(1);
        }
        command.env("LOCALAPPDATA", path);
    }
    command.env_remove("ELECTRON_RUN_AS_NODE");
    // No pipe buffers or browser-inherited standard handles can keep activation alive.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The GUI takes over its own service lifetime; URI activation must return immediately.
    #[allow(clippy::zombie_processes)]
    let _child = command.spawn().map_err(|_| 1)?;
    trace("child-spawned");
    Ok(0)
}
pub fn run() -> i32 {
    let result = || -> Result<i32, i32> {
        let args: Vec<_> = std::env::args().skip(1).collect();
        if args.len() != 1 {
            return Err(1);
        }
        let register = args[0] == "--register";
        let remove = args[0] == "--unregister";
        if !register && !remove && !association(&args[0]) {
            trace("activation-invalid");
            return Err(1);
        }
        if !register && !remove {
            trace("activation-received");
        }
        let exe = canonical(&std::env::current_exe().map_err(|_| 1)?)?;
        let file = File::open(exe.parent().ok_or(1)?.join("launcher.json")).map_err(|_| 1)?;
        if file.metadata().map_err(|_| 1)?.len() > 262144 {
            return Err(1);
        }
        let mut bytes = Vec::new();
        file.take(262145).read_to_end(&mut bytes).map_err(|_| 1)?;
        if bytes.len() > 262144 {
            return Err(1);
        }
        let settings: Settings = serde_json::from_slice(&bytes).map_err(|_| 1)?;
        if settings.version != 1 || settings.install_timeout_ms > 2147483647 {
            return Err(1);
        }
        if register || remove {
            registration(&settings, &exe, remove)?;
            return Ok(0);
        }
        activate(&settings, &args[0])
    };
    result().unwrap_or_else(|code| {
        trace("activation-error");
        code
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_only_fixed_association_uris() {
        let uri = format!("mcp-proxy://associate/{}", "a".repeat(43));
        assert!(association(&uri));
        assert!(association(&format!(
            "{uri}?v=2&origin=https%3A%2F%2Fdsh.example"
        )));
        assert!(!association(&format!(
            "{uri}?v=2&origin=https%3A%2F%2Fdsh.example#ignored"
        )));
        for suffix in [
            "?v=2&origin=http%3A%2F%2Fdsh.example",
            "?v=2&origin=https%3A%2F%2Fdsh.example%2Fpath",
            "?v=2&v=2",
            "?v=2&origin=https%3A%2F%2Fdsh.example&extra=1",
            "\"",
            "\n",
        ] {
            assert!(!association(&format!("{uri}{suffix}")));
        }
        assert!(!association("--register"));
        assert!(!helper_name("../mcp-proxy-aaaaaaaaaaaa.exe"));
        assert!(helper_name("mcp-proxy-aaaaaaaaaaaa.exe"));
    }
}
