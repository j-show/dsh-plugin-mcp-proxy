use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, time::Duration};
type Files = BTreeMap<String, Option<String>>;
#[derive(Serialize, Deserialize)]
struct Receipt {
    version: u32,
    owner: String,
    recipe: String,
    files: Files,
    removing: bool,
}
const REGISTER:&str="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
#[cfg(target_os = "macos")]
pub(super) fn install(options: &Options, exe: &Path, remove: bool) -> Result<(), RuntimeError> {
    install_at(
        options,
        exe,
        &dirs::home_dir().ok_or(RuntimeError::InvalidSettings)?,
        remove,
        execute,
    )
}
fn tree(root: &Path) -> Result<Option<Files>, RuntimeError> {
    match fs::symlink_metadata(root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_dir() && !linked(&meta) => {}
        _ => return Err(RuntimeError::StorageConflict),
    }
    fn visit(root: &Path, dir: &Path, files: &mut Files, depth: usize) -> Result<(), RuntimeError> {
        if depth > 32 {
            return Err(RuntimeError::TooLarge);
        }
        for entry in fs::read_dir(dir).map_err(|_| RuntimeError::StorageUnavailable)? {
            let path = entry.map_err(|_| RuntimeError::StorageUnavailable)?.path();
            let meta = fs::symlink_metadata(&path).map_err(|_| RuntimeError::StorageUnavailable)?;
            if linked(&meta) || files.len() >= 4096 {
                return Err(RuntimeError::StorageConflict);
            }
            let key = path
                .strip_prefix(root)
                .map_err(|_| RuntimeError::StorageConflict)?
                .to_str()
                .ok_or(RuntimeError::StorageConflict)?
                .replace('\\', "/");
            if meta.is_dir() {
                files.insert(key, None);
                visit(root, &path, files, depth + 1)?;
            } else if meta.is_file() {
                files.insert(
                    key,
                    Some(digest(
                        public_file(&path)?.ok_or(RuntimeError::StorageConflict)?,
                    )),
                );
            } else {
                return Err(RuntimeError::StorageConflict);
            }
        }
        Ok(())
    }
    let mut files = Files::new();
    visit(root, root, &mut files, 0)?;
    Ok(Some(files))
}
fn verify(app: &Path, recorded: &Files, missing: bool) -> Result<(), RuntimeError> {
    if let Some(actual) = tree(app)? {
        if actual
            .iter()
            .any(|(key, value)| recorded.get(key) != Some(value))
            || (!missing && actual.len() != recorded.len())
        {
            return Err(RuntimeError::StorageConflict);
        }
    } else if !missing {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(())
}
fn remove_app(app: &Path, recorded: &Files) -> Result<(), RuntimeError> {
    verify(app, recorded, true)?;
    let Some(files) = tree(app)? else {
        return Ok(());
    };
    for (key, hash) in &files {
        if hash.is_some() {
            fs::remove_file(app.join(key)).map_err(|_| RuntimeError::StorageUnavailable)?;
        }
    }
    let mut dirs = files
        .iter()
        .filter(|(_, hash)| hash.is_none())
        .map(|(key, _)| key)
        .collect::<Vec<_>>();
    dirs.sort_by_key(|key| std::cmp::Reverse(key.len()));
    for dir in dirs {
        fs::remove_dir(app.join(dir)).map_err(|_| RuntimeError::StorageUnavailable)?;
    }
    fs::remove_dir(app).map_err(|_| RuntimeError::StorageUnavailable)
}
fn recipe(options: &Options, exe: &Path) -> Result<String, RuntimeError> {
    let dsh = options.legacy_home()?;
    let paths = [exe, &options.settings, &dsh];
    for path in paths {
        if !path.is_absolute()
            || path
                .to_str()
                .is_none_or(|value| value.chars().any(|c| c < ' ' || c == '\u{7f}'))
        {
            return Err(RuntimeError::InvalidSettings);
        }
    }
    let command = [
        "/usr/bin/env".to_owned(),
        format!("DSH_HOME={}", dsh.display()),
        exe.to_str().unwrap().into(),
        "--config".into(),
        options.settings.to_str().unwrap().into(),
    ]
    .iter()
    .map(|value| quote_shell(value))
    .collect::<Vec<_>>()
    .join(" ")
        + " ";
    let literal = format!("\"{}\"", command.replace('\\', "\\\\").replace('"', "\\\""));
    Ok(format!("on open location incomingUrl\ntry\ndo shell script ({literal} & quoted form of incomingUrl & \" >/dev/null 2>&1 &\")\nend try\nend open location\n"))
}
fn default_handler(
    run: &mut impl FnMut(&str, &[&str]) -> Result<String, RuntimeError>,
) -> Result<String, RuntimeError> {
    let script="use framework \"AppKit\"\nuse scripting additions\nset targetURL to current application's NSURL's URLWithString:\"mcp-proxy://associate/\"\nset targetApp to current application's NSWorkspace's sharedWorkspace()'s URLForApplicationToOpenURL:targetURL\nif targetApp is missing value then return \"\"\nreturn targetApp's |path|() as text";
    let value = run("/usr/bin/osascript", &["-e", script])?
        .trim()
        .to_owned();
    if !value.is_empty()
        && (!Path::new(&value).is_absolute() || value.chars().any(|c| c < ' ' || c == '\u{7f}'))
    {
        return Err(RuntimeError::StorageConflict);
    }
    Ok(value)
}
fn publish(
    file: &mut crate::storage::Transaction<'_>,
    receipt: &Receipt,
) -> Result<(), RuntimeError> {
    file.write(&serde_json::to_vec(receipt).map_err(|_| RuntimeError::InvalidFrame)?)
}
fn install_at(
    options: &Options,
    exe: &Path,
    home: &Path,
    remove: bool,
    mut run: impl FnMut(&str, &[&str]) -> Result<String, RuntimeError>,
) -> Result<(), RuntimeError> {
    if !home.is_absolute() {
        return Err(RuntimeError::InvalidSettings);
    }
    let directory = home.join("Library/Application Support/dsh-mcp-proxy");
    let filename = directory.join("uri.json");
    let app = home.join("Applications/mcp-proxy.app");
    let owner = digest(
        options
            .legacy_home()?
            .join("profiles/mcp-proxy")
            .to_str()
            .ok_or(RuntimeError::InvalidSettings)?
            .as_bytes(),
    );
    if remove
        && matches!(fs::symlink_metadata(&filename),Err(error)if error.kind()==std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    crate::storage::transaction(&filename, Duration::from_secs(30), |file| {
        let mut previous: Option<Receipt> = file
            .read()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|_| RuntimeError::StorageConflict)?;
        if let Some(value) = &previous {
            if value.version != 1
                || value.owner != owner
                || value.files.keys().any(|path| {
                    path.split('/')
                        .any(|part| part.is_empty() || part == "." || part == "..")
                        || path.chars().any(|c| c == '\\' || c == ':' || c < ' ')
                })
            {
                return Err(RuntimeError::StorageConflict);
            }
        }
        if remove || previous.as_ref().is_some_and(|v| v.removing) {
            if let Some(mut value) = previous.take() {
                verify(&app, &value.files, value.removing)?;
                if !value.removing {
                    if app.exists() {
                        run(REGISTER, &["-u", app.to_str().unwrap()])?;
                    }
                    value.removing = true;
                    publish(file, &value)?;
                }
                remove_app(&app, &value.files)?;
                file.remove()?;
            }
            if remove {
                return Ok(());
            }
        }
        let text = recipe(options, exe)?;
        let recipe_hash = digest(&text);
        let existing = tree(&app)?;
        let handler = default_handler(&mut run)?;
        if !handler.is_empty() && Path::new(&handler) != app {
            return Err(RuntimeError::StorageConflict);
        }
        if previous.as_ref().is_some_and(|v| v.recipe != recipe_hash) {
            return Err(RuntimeError::StorageConflict);
        }
        if existing.is_some() {
            verify(
                &app,
                &previous
                    .as_ref()
                    .ok_or(RuntimeError::StorageConflict)?
                    .files,
                false,
            )?;
        } else {
            use rand_core::{OsRng, RngCore};
            let stage = directory.join(format!("build-{:016x}", OsRng.next_u64()));
            fs::create_dir(&stage).map_err(|_| RuntimeError::StorageUnavailable)?;
            let result = (|| {
                let staged = stage.join("mcp-proxy.app");
                run(
                    "/usr/bin/osacompile",
                    &["-o", staged.to_str().unwrap(), "-e", &text],
                )?;
                let plist = staged.join("Contents/Info.plist");
                run(
                    "/usr/bin/defaults",
                    &[
                        "write",
                        plist.to_str().unwrap(),
                        "CFBundleIdentifier",
                        "-string",
                        "ai.deepseek.dsh.mcp-proxy",
                    ],
                )?;
                for edit in [
                    "Add :LSUIElement bool true",
                    "Add :CFBundleURLTypes array",
                    "Add :CFBundleURLTypes:0 dict",
                    "Add :CFBundleURLTypes:0:CFBundleTypeRole string Viewer",
                    "Add :CFBundleURLTypes:0:CFBundleURLName string ai.deepseek.dsh.mcp-proxy",
                    "Add :CFBundleURLTypes:0:CFBundleURLSchemes array",
                    "Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string mcp-proxy",
                ] {
                    run(
                        "/usr/libexec/PlistBuddy",
                        &["-c", edit, plist.to_str().unwrap()],
                    )?;
                }
                run(
                    "/usr/bin/codesign",
                    &["--force", "--sign", "-", staged.to_str().unwrap()],
                )?;
                let files = tree(&staged)?.ok_or(RuntimeError::Unavailable)?;
                if !files.contains_key("Contents/MacOS/applet")
                    || !files.contains_key("Contents/Info.plist")
                {
                    return Err(RuntimeError::Unavailable);
                }
                crate::storage::prepare_directory(app.parent().unwrap())?;
                publish(
                    file,
                    &Receipt {
                        version: 1,
                        owner: owner.clone(),
                        recipe: recipe_hash,
                        files,
                        removing: false,
                    },
                )?;
                fs::rename(&staged, &app).map_err(|_| RuntimeError::StorageUnavailable)
            })();
            // The stage was exclusively created inside this private receipt directory.
            let cleaned = fs::remove_dir_all(&stage).map_err(|_| RuntimeError::StorageUnavailable);
            result?;
            cleaned?;
        }
        run(REGISTER, &["-f", app.to_str().unwrap()])?;
        if Path::new(&default_handler(&mut run)?) != app {
            return Err(RuntimeError::StorageConflict);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn macos_registration_publishes_receipt_before_bundle_then_removes_only_owned_files() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = fixture.path();
        let app = root.join("Applications/mcp-proxy.app");
        let options = Options {
            legacy_home: None,
            settings: root.join("s.json"),
            data: root.join("data"),
            workspace: root.join("workspace"),
            resources: None,
            cwd: root.into(),
        };
        let mut selected = false;
        install_at(
            &options,
            &root.join("native app"),
            root,
            false,
            |program, args| {
                if program == "/usr/bin/osascript" {
                    return Ok(if selected {
                        app.to_string_lossy().into_owned()
                    } else {
                        String::new()
                    });
                }
                if program == "/usr/bin/osacompile" {
                    let stage = Path::new(args[1]);
                    fs::create_dir_all(stage.join("Contents/MacOS")).unwrap();
                    fs::write(stage.join("Contents/MacOS/applet"), b"applet").unwrap();
                    fs::write(stage.join("Contents/Info.plist"), b"plist").unwrap();
                }
                if program == REGISTER {
                    assert!(app.is_dir());
                    assert!(root
                        .join("Library/Application Support/dsh-mcp-proxy/uri.json")
                        .is_file());
                    selected = true;
                }
                Ok(String::new())
            },
        )
        .unwrap();
        install_at(
            &options,
            &root.join("native app"),
            root,
            true,
            |program, args| {
                assert_eq!(program, REGISTER);
                assert_eq!(args[0], "-u");
                Ok(String::new())
            },
        )
        .unwrap();
        assert!(!app.exists());
    }
    #[test]
    fn macos_changed_bundle_and_unrecognized_receipt_are_never_removed() {
        let fixture = crate::storage::tests::Fixture::new();
        let root = fixture.path();
        let app = root.join("mcp-proxy.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/MacOS/applet"), b"owned").unwrap();
        let recorded = tree(&app).unwrap().unwrap();
        assert!(verify(&app, &recorded, false).is_ok());
        std::fs::write(app.join("Contents/MacOS/applet"), b"modified").unwrap();
        assert_eq!(
            verify(&app, &recorded, true),
            Err(RuntimeError::StorageConflict)
        );
        assert!(app.join("Contents/MacOS/applet").exists());
    }
    #[test]
    fn macos_recipe_quotes_paths_and_invokes_only_the_native_executable() {
        let root = std::path::PathBuf::from(if cfg!(windows) { r"C:\test" } else { "/test" });
        let options = Options {
            legacy_home: None,
            settings: root.join("s ' file.json"),
            data: root.join("data"),
            workspace: root.join("workspace"),
            resources: None,
            cwd: root.clone(),
        };
        let text = recipe(&options, &root.join("app")).unwrap();
        assert!(text.contains("--config"));
        assert!(text.contains("quoted form of incomingUrl"));
        assert!(!text.contains("node"));
        assert!(!text.contains("desktop-host"));
        assert!(text.contains("'\\\\''"));
    }
}
