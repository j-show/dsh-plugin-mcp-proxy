use super::{blocking, credentials::Credentials};
use crate::{
    mcp::{pool::unique, transport::http},
    RuntimeError,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) async fn redeem(
    credentials: Arc<Credentials>,
    activation: Value,
    previous: Option<Value>,
    stop: CancellationToken,
) -> Result<Value, RuntimeError> {
    let origin = activation["origin"]
        .as_str()
        .ok_or(RuntimeError::InvalidActivation)?
        .to_owned();
    if previous
        .as_ref()
        .is_some_and(|entry| entry["origin"] != origin)
    {
        return Err(RuntimeError::OriginMismatch);
    }
    let reference = format!("MCP_PROXY_DEVICE_{:X}", Sha256::digest(origin.as_bytes()));
    let key = reference.clone();
    let identity = blocking(move || credentials.identity(&key, true)).await?;
    let challenge = serde_json::json!({"v":1,"kind":"challenge","origin":origin,"generation":"pairing","nonce":activation["requestId"]});
    let body = serde_json::json!({"requestId":activation["requestId"],"registration":identity.registration(&challenge,&origin)?});
    let ca = previous
        .as_ref()
        .and_then(|entry| entry["caFile"].as_str())
        .map(std::path::PathBuf::from);
    let ca_for_client = ca.clone();
    let client = blocking(move || http::client(ca_for_client.as_deref())).await?;
    let work = async {
        let mut response = client
            .post(format!("{origin}/mcp-proxy/pair"))
            .json(&body)
            .send()
            .await
            .map_err(|_| RuntimeError::Network)?;
        if response.status().as_u16() != 200 {
            return Err(RuntimeError::Network);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| RuntimeError::Network)? {
            if bytes.len() + chunk.len() > 8192 {
                return Err(RuntimeError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| RuntimeError::Network)?;
        let object = value.as_object().ok_or(RuntimeError::Network)?;
        let path = value["upgradePath"].as_str().ok_or(RuntimeError::Network)?;
        if object.len() != 2
            || value["endpointId"] != identity.endpoint_id()
            || path.len() < 2
            || !path.starts_with('/')
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        {
            return Err(RuntimeError::Network);
        }
        let mut server = serde_json::json!({"id":previous.as_ref().and_then(|entry|entry["id"].as_str()).map(str::to_owned).unwrap_or_else(unique),"origin":origin,"mode":"device","identityRef":reference,"enabled":true,"upgradePath":path});
        if let Some(ca) = ca {
            server["caFile"] = ca.to_string_lossy().as_ref().into();
        }
        Ok(server)
    };
    tokio::select! {_=stop.cancelled()=>Err(RuntimeError::Cancelled),result=tokio::time::timeout(std::time::Duration::from_secs(10),work)=>result.map_err(|_|RuntimeError::Network)?}
}
