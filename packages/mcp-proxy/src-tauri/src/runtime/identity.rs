//! Node-compatible installation identity. Private key material is never Debug/Serialize.
use crate::{wire, RuntimeError};
use base64::{
    alphabet,
    engine::{
        general_purpose::{STANDARD, URL_SAFE_NO_PAD},
        DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig,
    },
    Engine,
};
use ed25519_dalek::{
    pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePublicKey},
    Signature, Signer, SigningKey, VerifyingKey,
};
use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub struct InstallationIdentity {
    key: SigningKey,
    public_key: String,
    endpoint: String,
}
fn endpoint(key: &VerifyingKey) -> Result<String, RuntimeError> {
    let der = key
        .to_public_key_der()
        .map_err(|_| RuntimeError::InvalidIdentity)?;
    Ok(format!("{:x}", Sha256::digest(der.as_bytes())))
}
fn proof_bytes(
    challenge: &Value,
    endpoint: &str,
    public_key: &str,
) -> Result<Vec<u8>, RuntimeError> {
    wire::validate_frame(challenge).map_err(|_| RuntimeError::InvalidProof)?;
    if challenge["kind"] != "challenge" {
        return Err(RuntimeError::InvalidProof);
    }
    Ok(wire::json_stringify(&json!([
        1,
        "mcp-proxy-register",
        challenge["origin"],
        challenge["generation"],
        challenge["nonce"],
        endpoint,
        public_key
    ]))
    .into_bytes())
}
impl InstallationIdentity {
    fn from_key(key: SigningKey) -> Result<Self, RuntimeError> {
        let verifying = key.verifying_key();
        let public_key = verifying
            .to_public_key_pem(Default::default())
            .map_err(|_| RuntimeError::InvalidIdentity)?
            .replace("\r\n", "\n");
        Ok(Self {
            key,
            public_key,
            endpoint: endpoint(&verifying)?,
        })
    }
    pub fn generate() -> Result<Self, RuntimeError> {
        let mut seed = Zeroizing::new([0_u8; 32]);
        OsRng
            .try_fill_bytes(&mut *seed)
            .map_err(|_| RuntimeError::InvalidIdentity)?;
        Self::from_key(SigningKey::from_bytes(&seed))
    }
    pub fn restore(pem: &str) -> Result<Self, RuntimeError> {
        Self::from_key(SigningKey::from_pkcs8_pem(pem).map_err(|_| RuntimeError::InvalidIdentity)?)
    }
    /// RFC8410 PKCS8 v1 encoding, matching Node's export representation.
    pub fn export_private_key(&self) -> Zeroizing<String> {
        let mut der = Zeroizing::new(vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ]);
        der.extend_from_slice(self.key.as_bytes());
        let encoded = Zeroizing::new(STANDARD.encode(&*der));
        Zeroizing::new(format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            &*encoded
        ))
    }
    pub fn registration(&self, challenge: &Value, origin: &str) -> Result<Value, RuntimeError> {
        let bytes = proof_bytes(challenge, &self.endpoint, &self.public_key)?;
        if challenge["origin"].as_str() != Some(origin) {
            return Err(RuntimeError::OriginMismatch);
        }
        Ok(
            json!({"v":1,"kind":"register","endpointId":self.endpoint,"publicKey":self.public_key,"signature":URL_SAFE_NO_PAD.encode(self.key.sign(&bytes).to_bytes())}),
        )
    }
    pub fn public_key(&self) -> &str {
        &self.public_key
    }
    pub fn endpoint_id(&self) -> &str {
        &self.endpoint
    }
}
pub fn verify_registration(frame: &Value, challenge: &Value) -> Result<String, RuntimeError> {
    let checked = || -> Option<String> {
        wire::validate_frame(frame).ok()?;
        if frame["kind"] != "register" {
            return None;
        }
        let public = frame["publicKey"].as_str()?;
        let key = VerifyingKey::from_public_key_pem(public).ok()?;
        let id = endpoint(&key).ok()?;
        if frame["endpointId"].as_str()? != id {
            return None;
        }
        let signature = frame["signature"].as_str()?;
        if signature.len() != 86
            || !signature
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return None;
        }
        // Node accepts nonzero unused trailing base64url bits; retain that boundary.
        let decoder = GeneralPurpose::new(
            &alphabet::URL_SAFE,
            GeneralPurposeConfig::new()
                .with_decode_padding_mode(DecodePaddingMode::RequireNone)
                .with_decode_allow_trailing_bits(true),
        );
        let bytes = decoder.decode(signature).ok()?;
        let signature = Signature::from_slice(&bytes).ok()?;
        key.verify_strict(&proof_bytes(challenge, &id, public).ok()?, &signature)
            .ok()?;
        Some(id)
    };
    checked().ok_or(RuntimeError::InvalidProof)
}
