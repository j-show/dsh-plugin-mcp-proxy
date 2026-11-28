use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn current_source_identity() -> String {
    const SCRIPT: &str = "../scripts/build/native-source.mjs";
    for input in [
        SCRIPT,
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "tauri.conf.json",
        "src",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let output = Command::new("node")
        .arg(SCRIPT)
        .output()
        .expect("Cannot run native source fingerprint tool");
    assert!(
        output.status.success(),
        "Cannot compute native source identity"
    );
    let identity = String::from_utf8(output.stdout).expect("Invalid native source fingerprint");
    assert!(
        identity.len() == 64 && identity.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid native source fingerprint"
    );
    identity
}

fn verify_prepared(config: &serde_json::Value, digest: &str) {
    let resources = config
        .pointer("/bundle/resources")
        .and_then(|v| v.as_object())
        .expect("Missing native resource mapping");
    let (directory, destination) = resources
        .iter()
        .next()
        .expect("Missing native resource directory");
    assert!(
        resources.len() == 1 && destination == "resources/",
        "Invalid native resource mapping"
    );
    let local = fs::canonicalize("../.local").expect("Missing package-local resources");
    let directory =
        fs::canonicalize(directory).expect("Prepared resources missing. Repeat development initialization or rerun the platform build.");
    assert!(
        directory.starts_with(local),
        "Resources belong to another checkout"
    );
    if let Some(dev) = config.pointer("/plugins/mcpProxyDevelopment") {
        assert!(
            std::env::var("PROFILE").as_deref() == Ok("debug"),
            "Development overrides require a debug build"
        );
        let dev_path = dev
            .pointer("/environment/MCP_PROXY_DEV_RESOURCES")
            .and_then(|v| v.as_str())
            .expect("Missing development resource path");
        assert_eq!(
            fs::canonicalize(Path::new(dev_path)).expect("Missing development resources"),
            directory,
            "Development resources differ from bundle mapping"
        );
    }
    let inventory = directory.join("mcp-runtime.json");
    println!("cargo:rerun-if-changed={}", inventory.display());
    let bytes = fs::read(inventory).expect("Prepared inventory missing. Repeat development initialization or rerun the platform build.");
    assert_eq!(
        format!("{:x}", Sha256::digest(bytes)),
        digest,
        "Prepared inventory changed. Repeat development initialization or rerun the platform build."
    );
}

fn main() {
    println!(
        "cargo:rustc-env=MCP_PROXY_RUNTIME_TARGET={}",
        std::env::var("TARGET").expect("Missing Cargo target")
    );
    // Pure runtime-core tests do not require WebView tooling or prepared Node resources.
    // Default desktop builds retain the existing binding and Tauri build behavior below.
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
        #[cfg(windows)]
        tauri_winres::WindowsResource::new()
            .set("FileDescription", env!("CARGO_PKG_NAME"))
            .compile_for(&["mcp-proxy-uri"])
            .expect("Cannot add Windows URI launcher version metadata");
        return;
    }
    println!("cargo:rerun-if-env-changed=MCP_PROXY_RUNTIME_SHA256");
    println!("cargo:rerun-if-env-changed=MCP_PROXY_NATIVE_CODE_SHA256");
    println!("cargo:rerun-if-env-changed=TAURI_CONFIG");
    let code = current_source_identity();
    if let Ok(expected) = std::env::var("MCP_PROXY_NATIVE_CODE_SHA256") {
        assert_eq!(
            expected, code,
            "Native sources changed during platform build"
        );
    }
    println!("cargo:rustc-env=MCP_PROXY_NATIVE_CODE_SHA256={code}");
    if let Ok(config) = std::env::var("TAURI_CONFIG") {
        let config: serde_json::Value =
            serde_json::from_str(&config).expect("Invalid Tauri override");
        if let Some(build) = config.pointer("/plugins/mcpProxyBuild") {
            let digest = build["sha256"]
                .as_str()
                .expect("Missing prepared runtime digest");
            assert!(
                digest.len() == 64 && digest.bytes().all(|v| v.is_ascii_hexdigit()),
                "Invalid prepared runtime digest"
            );
            assert_eq!(
                build["target"].as_str(),
                std::env::var("TARGET").ok().as_deref(),
                "Prepared runtime target mismatch; use root platform build commands"
            );
            if let Ok(explicit) = std::env::var("MCP_PROXY_RUNTIME_SHA256") {
                assert_eq!(explicit, digest, "Conflicting runtime digest bindings");
            }
            println!("cargo:rustc-env=MCP_PROXY_RUNTIME_SHA256={digest}");
            // Older Windows resource sets contain a launcher pinned to the old service build.
            if let Some(pinned) = build.get("codeSha256") {
                assert_eq!(pinned.as_str(), Some(code.as_str()), "Pinned build configuration is stale. Rerun pnpm init:local dev for development or restart the platform build.");
            }
            verify_prepared(&config, digest);
        }
    }
    tauri_build::build()
}
