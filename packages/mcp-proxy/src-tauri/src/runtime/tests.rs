use super::{activation, identity, wire, RuntimeError};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[test]
fn resolves_settings_like_the_owned_ts_parser() {
    let rows: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-settings-paths.json"
    ))
    .unwrap();
    let platform = if cfg!(windows) { "win32" } else { "posix" };
    for row in rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["platform"] == platform)
    {
        let input = row["input"].clone();
        let actual = super::settings::resolve_settings(
            &input,
            std::path::Path::new(row["parent"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(actual, row["expected"]);
        assert_eq!(input, row["input"]);
    }
    assert_eq!(
        super::settings::resolve_settings(&serde_json::json!({}), std::path::Path::new("relative")),
        Err(RuntimeError::InvalidSettings)
    );
}

fn reference() -> Value {
    serde_json::from_str(include_str!("../../../tests/fixtures/rust-runtime-v1.json")).unwrap()
}

#[test]
fn admits_the_same_frames_as_the_current_ts_api() {
    for (index, row) in reference()["admission"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        if row.get("expectedCanonical").is_some() {
            continue;
        }
        let result = wire::decode_frame(
            row["json"].as_str().unwrap(),
            row["maxBytes"].as_u64().unwrap() as usize,
        );
        assert_eq!(
            result.is_ok(),
            row["accepted"].as_bool().unwrap(),
            "admission case {index}"
        );
        if let Ok(value) = result {
            assert_eq!(
                value.scalar_value().unwrap(),
                &row["value"],
                "admission value {index}"
            );
        }
    }
}

#[test]
fn fingerprints_catalogs_like_js_including_unicode_key_and_number_ordering() {
    for row in reference()["catalogs"].as_array().unwrap() {
        assert_eq!(
            wire::catalog_fingerprint(&row["value"]).unwrap(),
            row["fingerprint"].as_str().unwrap()
        );
    }
}

#[test]
fn restores_the_same_installation_and_signs_the_ts_challenge() {
    // Public deterministic fixture key derived in memory; never an installation credential.
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend(0_u8..32);
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(der)
    );
    let expected = &reference()["identity"];
    let identity = identity::InstallationIdentity::restore(&pem).unwrap();
    let exported = identity.export_private_key();
    assert_eq!(
        format!("{:x}", Sha256::digest(exported.as_bytes())),
        expected["privatePemSha256"]
    );
    assert_eq!(
        identity::InstallationIdentity::restore(&exported)
            .unwrap()
            .endpoint_id(),
        identity.endpoint_id()
    );
    assert_eq!(identity.public_key(), expected["registration"]["publicKey"]);
    assert_eq!(
        identity.endpoint_id(),
        expected["registration"]["endpointId"]
    );
    let proof = identity
        .registration(&expected["challenge"], "https://dsh.example.test")
        .unwrap();
    assert_eq!(proof, expected["registration"]);
    assert_eq!(
        identity::verify_registration(&proof, &expected["challenge"]).unwrap(),
        identity.endpoint_id()
    );
    assert_eq!(
        identity
            .registration(&expected["challenge"], "https://another.example.test")
            .unwrap_err(),
        RuntimeError::OriginMismatch
    );
    let mut replay = expected["challenge"].clone();
    replay["nonce"] = Value::String("another_nonce".into());
    assert_eq!(
        identity::verify_registration(&proof, &replay).unwrap_err(),
        RuntimeError::InvalidProof
    );
}

#[test]
fn parses_activation_without_changing_the_existing_uri_contract() {
    for row in reference()["activation"].as_array().unwrap() {
        let result = activation::parse_activation(row["uri"].as_str().unwrap());
        assert_eq!(result.is_ok(), row["accepted"].as_bool().unwrap());
        if let Ok(value) = result {
            assert_eq!(value, row["value"]);
        }
    }
}

#[test]
fn never_exposes_rejected_frames_in_errors() {
    let secret = "sensitive-invalid-frame";
    let error = wire::decode_frame(secret, 1024).unwrap_err();
    assert!(!error.to_string().contains(secret));
    assert!(!format!("{error:?}").contains(secret));
}

#[test]
fn generated_installation_keys_are_distinct_and_restore_without_changing_identity() {
    let first = identity::InstallationIdentity::generate().unwrap();
    let second = identity::InstallationIdentity::generate().unwrap();
    assert_ne!(first.endpoint_id(), second.endpoint_id());
    assert_eq!(
        identity::InstallationIdentity::restore(&first.export_private_key())
            .unwrap()
            .endpoint_id(),
        first.endpoint_id()
    );
    assert_eq!(
        identity::InstallationIdentity::restore("invalid key material")
            .err()
            .unwrap(),
        RuntimeError::InvalidIdentity
    );
    let challenge = reference()["identity"]["challenge"].clone();
    let registration = first
        .registration(&challenge, "https://dsh.example.test")
        .unwrap();
    assert_eq!(
        identity::verify_registration(&registration, &challenge).unwrap(),
        first.endpoint_id()
    );
    // Optional test-only public artifact for the independent TS verifier; never export the key.
    if let Some(file) = std::env::var_os("MCP_PROXY_PUBLIC_PROOF_OUTPUT") {
        let data = serde_json::json!({"challenge":challenge,"registration":registration,"endpointId":first.endpoint_id()});
        use std::io::Write;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)
            .unwrap();
        output
            .write_all(&serde_json::to_vec(&data).unwrap())
            .unwrap();
    }
}

#[test]
fn validates_managed_settings_against_the_existing_ts_parser() {
    let rows: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-settings-v2.json"
    ))
    .unwrap();
    for (index, row) in rows.as_array().unwrap().iter().enumerate() {
        assert_eq!(
            super::settings::validate_settings(&row["value"]).is_ok(),
            row["accepted"].as_bool().unwrap(),
            "settings admission {index}"
        );
    }
}

#[test]
fn accepts_lossless_json_edges_like_ts() {
    for row in reference()["admission"].as_array().unwrap() {
        if let Some(expected) = row["expectedCanonical"].as_str() {
            assert_eq!(
                wire::canonical_frame(row["json"].as_str().unwrap(), 1048576).unwrap(),
                expected
            );
        }
    }
}

#[test]
fn bounds_rejected_deep_json_without_recursive_parse_or_drop() {
    let text = format!(
        "{{\"v\":1,\"kind\":\"ping\",\"unexpected\":{}0{}}}",
        "[".repeat(20_000),
        "]".repeat(20_000)
    );
    assert_eq!(
        wire::decode_frame(&text, text.len()).unwrap_err(),
        RuntimeError::InvalidFrame
    );
    assert_eq!(
        wire::decode_frame(&text, text.len() - 1).unwrap_err(),
        RuntimeError::TooLarge
    );
}

#[test]
fn opaque_string_markers_cannot_collide_with_user_json_values() {
    let text = r#"{"v":1,"kind":"result","id":"i","generation":"g","result":{"content":[{"a":"\ud800","b":"\u0000mcp-rust-json:0","\ud800":1,"\ud800":2}]}}"#;
    let expected = r#"{"generation":"g","id":"i","kind":"result","result":{"content":[{"a":"\ud800","b":"\u0000mcp-rust-json:0","\ud800":2}]},"v":1}"#;
    assert_eq!(wire::canonical_frame(text, 10_000).unwrap(), expected);
    let frame = wire::decode_frame(text, 10_000).unwrap();
    assert_eq!(frame.string_field("id"), Some("i"));
    assert!(frame
        .json_field("result")
        .unwrap()
        .contains(r#""a":"\ud800""#));
    assert!(frame.scalar_value().is_none());
}

#[test]
fn duplicate_deep_values_are_disposed_without_recursive_drop() {
    const CHILD: &str = "MCP_PROXY_DUPLICATE_JSON_TEST";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::duplicate_deep_values_are_disposed_without_recursive_drop",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let text = format!("{{\"v\":1,\"kind\":\"invoke\",\"id\":\"i\",\"generation\":\"g\",\"revision\":\"r\",\"service\":\"s\",\"name\":\"n\",\"timeoutMs\":1,\"args\":{{\"a\":{}0{},\"a\":0}}}}", "[".repeat(20_000), "]".repeat(20_000));
    let frame = wire::decode_frame(&text, text.len()).unwrap();
    assert!(frame.canonical_json().contains("\"args\":{\"a\":0}"));
}
