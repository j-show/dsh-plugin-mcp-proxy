//! Durable v1 desktop launcher receipts; no local DSH or Node process is needed.
use crate::{
    service::Options,
    storage::{self, Transaction},
    RuntimeError,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
const REGISTRY: &str = r"Software\Classes\mcp-proxy";
const WAIT: Duration = Duration::from_secs(30);
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn helper_name(name: &str) -> bool {
    name.strip_prefix("mcp-proxy-")
        .and_then(|name| name.strip_suffix(".exe"))
        .is_some_and(|name| {
            name.len() == 12
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}
fn regular(path: &Path) -> Result<(), RuntimeError> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).map_err(|_| RuntimeError::StorageUnavailable)?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(())
}
fn bytes(path: &Path) -> Result<Vec<u8>, RuntimeError> {
    regular(path)?;
    crate::files::read(path, 64 * 1024 * 1024).map_err(|_| RuntimeError::StorageUnavailable)
}
fn quote(path: &Path) -> Result<String, RuntimeError> {
    let value = path.to_str().ok_or(RuntimeError::InvalidSettings)?;
    if !path.is_absolute() || value.ends_with('\\') || value.chars().any(|c| c == '"' || c < ' ') {
        return Err(RuntimeError::InvalidSettings);
    }
    Ok(format!("\"{value}\""))
}
fn receipt(bytes: Option<&[u8]>, owner: &str) -> Result<Option<Value>, RuntimeError> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let value: Value = serde_json::from_slice(bytes).map_err(|_| RuntimeError::StorageConflict)?;
    if value["version"] != 1
        || value["owner"] != owner
        || value["registryKey"] != REGISTRY
        || !value["currentHelper"].as_str().is_some_and(helper_name)
        || value
            .get("previousLauncher")
            .is_some_and(|v| !v.as_str().is_some_and(helper_name))
        || value.get("phase").is_some_and(|v| v != "unregistered")
    {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(Some(value))
}
fn publish(file: &mut Transaction<'_>, value: &Value) -> Result<(), RuntimeError> {
    file.write(&serde_json::to_vec(value).map_err(|_| RuntimeError::InvalidFrame)?)
}
fn verify(path: &Path) -> Result<(), RuntimeError> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or(RuntimeError::StorageConflict)?;
    if !helper_name(name) || name != format!("mcp-proxy-{}.exe", &hash(&bytes(path)?)[..12]) {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(())
}
fn remove_helper(directory: &Path, name: &str) -> Result<(), RuntimeError> {
    let path = directory.join(name);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(RuntimeError::StorageUnavailable),
        Ok(_) => {
            verify(&path)?;
            fs::remove_file(path).map_err(|_| RuntimeError::StorageUnavailable)
        }
    }
}
fn retire(
    file: &mut Transaction<'_>,
    directory: &Path,
    value: &mut Value,
) -> Result<(), RuntimeError> {
    if let Some(previous) = value["previousLauncher"].as_str() {
        if value["currentHelper"] != previous {
            remove_helper(directory, previous)?;
        }
        value.as_object_mut().unwrap().remove("previousLauncher");
        publish(file, value)?;
    }
    Ok(())
}
pub(super) fn install(
    options: &Options,
    executable: &Path,
    remove: bool,
) -> Result<(), RuntimeError> {
    let source = options
        .resources
        .as_ref()
        .ok_or(RuntimeError::Unavailable)?
        .join("mcp-proxy-uri.exe");
    install_at(options, executable, &source, remove, run)
}
fn install_at(
    options: &Options,
    executable: &Path,
    source: &Path,
    remove: bool,
    mut run: impl FnMut(&Path, &str) -> Result<(), RuntimeError>,
) -> Result<(), RuntimeError> {
    let home = options.legacy_home()?;
    let profile = home.join("profiles/mcp-proxy");
    let directory = profile.join("mcp-proxy-os");
    let path = directory.join("launcher.json");
    let owner = hash(
        profile
            .to_str()
            .ok_or(RuntimeError::InvalidSettings)?
            .to_lowercase()
            .as_bytes(),
    );
    if remove
        && matches!(fs::symlink_metadata(&path),Err(error)if error.kind()==std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    storage::transaction(&path, WAIT, |file| {
        let mut previous = receipt(file.read(), &owner)?;
        if remove
            || previous
                .as_ref()
                .is_some_and(|v| v["phase"] == "unregistered")
        {
            if let Some(mut value) = previous.take() {
                if value["phase"] != "unregistered" {
                    let helper = directory.join(value["currentHelper"].as_str().unwrap());
                    verify(&helper)?;
                    run(&helper, "--unregister")?;
                    value["phase"] = json!("unregistered");
                    publish(file, &value)?;
                }
                for field in ["currentHelper", "previousLauncher"] {
                    if let Some(name) = value[field].as_str() {
                        remove_helper(&directory, name)?;
                    }
                }
                file.remove()?;
            }
            if remove {
                return Ok(());
            }
        }
        if let Some(value) = previous.as_mut() {
            if value.get("previousLauncher").is_some() {
                let helper = directory.join(value["currentHelper"].as_str().unwrap());
                verify(&helper)?;
                run(&helper, "--register")?;
                retire(file, &directory, value)?;
            }
        }
        let content = bytes(source)?;
        let name = format!("mcp-proxy-{}.exe", &hash(&content)[..12]);
        let target = directory.join(&name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                file.write_all(&content)
                    .map_err(|_| RuntimeError::StorageUnavailable)?;
                file.sync_all()
                    .map_err(|_| RuntimeError::StorageUnavailable)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if bytes(&target)? != content {
                    return Err(RuntimeError::StorageConflict);
                }
            }
            Err(_) => return Err(RuntimeError::StorageUnavailable),
        }
        let mut value = json!({"version":1,"owner":owner,"currentHelper":name,"registryKey":REGISTRY,"node":executable,"home":home,"associateArgs":format!("--config {}",quote(&options.settings)?),"installTimeoutMs":30000,"desktop":true,"electronRunAsNode":false});
        quote(executable)?;
        value["desktopBuild"] = json!(crate::service::runner::build_tag());
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = std::path::PathBuf::from(local);
            quote(&local)?;
            value["localAppData"] = json!(local);
        }
        if let Some(previous) = previous {
            if previous["currentHelper"] != name {
                value["previousLauncher"] = previous["currentHelper"].clone();
            }
        }
        publish(file, &value)?;
        verify(&target)?;
        run(&target, "--register")?;
        retire(file, &directory, &mut value)
    })
}
fn run(path: &Path, operation: &str) -> Result<(), RuntimeError> {
    use std::os::windows::process::CommandExt;
    let mut child = Command::new(path)
        .arg(operation)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| RuntimeError::Unavailable)?;
    let deadline = Instant::now() + WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(RuntimeError::Unavailable)
                }
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RuntimeError::Unavailable);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::tests::Fixture;
    use serde_json::Value;
    #[test]
    fn custom_legacy_home_keeps_v1_owner_and_uninstall_receipt_location() {
        let fixture = Fixture::new();
        let home = fixture.path().join("explicit-home");
        let options = Options {
            legacy_home: Some(fixture.path().join("unused/../explicit-home")),
            settings: fixture.path().join("s.json"),
            data: fixture.path().join("new-data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: fixture.path().into(),
        };
        let source = fixture.path().join("helper.exe");
        std::fs::write(&source, b"custom-home launcher").unwrap();
        let exe = std::env::current_exe().unwrap();
        install_at(&options, &exe, &source, false, |_, _| Ok(())).unwrap();
        let path = home.join("profiles/mcp-proxy/mcp-proxy-os/launcher.json");
        let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["home"], home.to_str().unwrap());
        assert_eq!(
            value["owner"],
            hash(
                home.join("profiles/mcp-proxy")
                    .to_str()
                    .unwrap()
                    .to_lowercase()
                    .as_bytes()
            )
        );
        install_at(&options, &exe, &source, true, |_, _| Ok(())).unwrap();
        assert!(!path.exists());
        assert!(!options.data.exists());
    }
    #[test]
    fn failed_registration_retains_receipt_then_upgrade_and_uninstall_recover() {
        let fixture = Fixture::new();
        let options = Options {
            legacy_home: None,
            settings: fixture.path().join("settings.json"),
            data: fixture.path().join("data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: fixture.path().into(),
        };
        let directory = options.data.join("dsh/profiles/mcp-proxy/mcp-proxy-os");
        let receipt = directory.join("launcher.json");
        let source = fixture.path().join("helper.exe");
        std::fs::write(&source, b"first owned helper").unwrap();
        let executable = std::env::current_exe().unwrap();
        assert_eq!(
            install_at(&options, &executable, &source, false, |_, _| Err(
                RuntimeError::Unavailable
            )),
            Err(RuntimeError::Unavailable)
        );
        let first: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert!(directory
            .join(first["currentHelper"].as_str().unwrap())
            .is_file());
        std::fs::write(&source, b"second owned helper").unwrap();
        install_at(&options, &executable, &source, false, |path, operation| {
            assert_eq!(operation, "--register");
            let current: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
            assert_eq!(
                path.file_name().unwrap(),
                current["currentHelper"].as_str().unwrap()
            );
            assert_eq!(current["previousLauncher"], first["currentHelper"]);
            assert_eq!(current["node"], executable.to_str().unwrap());
            assert_eq!(current["desktop"], true);
            assert_eq!(current["desktopBuild"], crate::service::runner::build_tag());
            Ok(())
        })
        .unwrap();
        assert!(!directory
            .join(first["currentHelper"].as_str().unwrap())
            .exists());
        assert_eq!(
            install_at(&options, &executable, &source, true, |_, _| Err(
                RuntimeError::Unavailable
            )),
            Err(RuntimeError::Unavailable)
        );
        assert!(receipt.is_file());
        install_at(&options, &executable, &source, true, |_, operation| {
            assert_eq!(operation, "--unregister");
            Ok(())
        })
        .unwrap();
        assert!(!receipt.exists());
    }
    #[test]
    fn refuses_unknown_receipt_and_changed_helper_without_os_side_effects() {
        let fixture = Fixture::new();
        let options = Options {
            legacy_home: None,
            settings: fixture.path().join("s.json"),
            data: fixture.path().join("data"),
            workspace: fixture.path().join("workspace"),
            resources: None,
            cwd: fixture.path().into(),
        };
        let source = fixture.path().join("helper.exe");
        std::fs::write(&source, b"owned helper").unwrap();
        let executable = std::env::current_exe().unwrap();
        install_at(&options, &executable, &source, false, |_, _| Ok(())).unwrap();
        let directory = options.data.join("dsh/profiles/mcp-proxy/mcp-proxy-os");
        let receipt = directory.join("launcher.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        std::fs::write(
            directory.join(value["currentHelper"].as_str().unwrap()),
            b"changed",
        )
        .unwrap();
        assert_eq!(
            install_at(&options, &executable, &source, true, |_, _| panic!(
                "must not run"
            )),
            Err(RuntimeError::StorageConflict)
        );
        value["owner"] = Value::String("0".repeat(64));
        crate::storage::update_file(&receipt, std::time::Duration::from_secs(1), |_| {
            Ok(((), Some(serde_json::to_vec(&value).unwrap())))
        })
        .unwrap();
        assert_eq!(
            install_at(&options, &executable, &source, false, |_, _| panic!(
                "must not run"
            )),
            Err(RuntimeError::StorageConflict)
        );
        assert!(receipt.exists());
    }
}
