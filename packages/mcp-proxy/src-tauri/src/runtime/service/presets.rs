use crate::{storage, stores::SettingsStore, RuntimeError};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn apply(
    resources: &Path,
    data: &Path,
    store: &SettingsStore,
) -> Result<(), RuntimeError> {
    let filename = resources.join("connection-presets.json");
    let bytes = match crate::files::read(&filename, 2097152) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(RuntimeError::InvalidSettings),
    };
    if std::fs::symlink_metadata(&filename)
        .map_err(|_| RuntimeError::InvalidSettings)?
        .file_type()
        .is_symlink()
    {
        return Err(RuntimeError::InvalidSettings);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| RuntimeError::InvalidSettings)?;
    let entries = value.as_array().ok_or(RuntimeError::InvalidSettings)?;
    if entries.len() > 32 {
        return Err(RuntimeError::InvalidSettings);
    }
    let mut known = std::collections::HashSet::new();
    let mut servers = Vec::new();
    for entry in entries {
        let object = entry.as_object().ok_or(RuntimeError::InvalidSettings)?;
        let origin = entry["origin"]
            .as_str()
            .ok_or(RuntimeError::InvalidSettings)?;
        let url = url::Url::parse(origin).map_err(|_| RuntimeError::InvalidSettings)?;
        if object.len() != 2
            || url.scheme() != "https"
            || url.origin().ascii_serialization() != origin
            || !known.insert(origin)
        {
            return Err(RuntimeError::InvalidSettings);
        }
        let pem = entry["certificate"]
            .as_str()
            .ok_or(RuntimeError::InvalidSettings)?
            .trim();
        if pem.len() > 65536 {
            return Err(RuntimeError::InvalidSettings);
        }
        let body = pem
            .strip_prefix("-----BEGIN CERTIFICATE-----")
            .and_then(|text| text.strip_suffix("-----END CERTIFICATE-----"))
            .ok_or(RuntimeError::InvalidSettings)?;
        if !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=\r\n".contains(&b))
        {
            return Err(RuntimeError::InvalidSettings);
        }
        let certificates = rustls_pemfile::certs(&mut pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| RuntimeError::InvalidSettings)?;
        if certificates.len() != 1 {
            return Err(RuntimeError::InvalidSettings);
        }
        let der = &certificates[0];
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(der.clone())
            .map_err(|_| RuntimeError::InvalidSettings)?;
        let encoded = STANDARD.encode(der.as_ref());
        let mut canonical = String::from("-----BEGIN CERTIFICATE-----\n");
        for line in encoded.as_bytes().chunks(64) {
            canonical
                .push_str(std::str::from_utf8(line).map_err(|_| RuntimeError::InvalidSettings)?);
            canonical.push('\n');
        }
        canonical.push_str("-----END CERTIFICATE-----\n");
        let file = data
            .join("trust")
            .join(format!("{:x}.pem", Sha256::digest(canonical.as_bytes())));
        let public = canonical.into_bytes();
        storage::update_file(&file, std::time::Duration::from_secs(5), |old| {
            if old.is_some_and(|old| old != public) {
                return Err(RuntimeError::StorageConflict);
            }
            Ok(((), if old.is_none() { Some(public) } else { None }))
        })?;
        let origin_hash = format!("{:x}", Sha256::digest(origin.as_bytes()));
        servers.push(serde_json::json!({"id":format!("deployment-{}",&origin_hash[..32]),"origin":origin,"enabled":false,"mode":"device","identityRef":format!("MCP_PROXY_DEVICE_{}",origin_hash.to_uppercase()),"caFile":file}));
    }
    if !servers.is_empty() {
        store.update(|mut value| {
            let existing = value["servers"]
                .as_array_mut()
                .ok_or(RuntimeError::InvalidSettings)?;
            for server in servers {
                if let Some(previous) = existing
                    .iter_mut()
                    .find(|entry| entry["origin"] == server["origin"])
                {
                    if previous.get("caFile").is_none() {
                        previous["caFile"] = server["caFile"].clone();
                    }
                } else {
                    existing.push(server);
                }
            }
            Ok(value)
        })?;
    }
    Ok(())
}
