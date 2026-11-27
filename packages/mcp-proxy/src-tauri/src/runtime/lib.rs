//! Native application runtime, shared by desktop, service and maintenance roles.
pub mod activation;
mod cli;
pub mod control;
pub mod credentials;
pub mod entry;
pub mod files;
pub mod host;
pub mod identity;
mod inspect;
mod json;
pub mod mcp;
#[path = "../supervisor_owner.rs"]
pub mod process;
pub mod remote;
pub mod service;
mod service_process;
pub mod settings;
pub mod storage;
pub mod stores;
pub mod uri;
pub mod wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeError {
    InvalidLimit,
    TooLarge,
    InvalidJson,
    InvalidFrame,
    InvalidIdentity,
    InvalidProof,
    OriginMismatch,
    InvalidActivation,
    InvalidSettings,
    InvalidCredentials,
    StorageUnavailable,
    StorageTimeout,
    StorageConflict,
    StoragePermission,
    Downstream,
    Cancelled,
    Network,
    UnsupportedProtocol,
    Unavailable,
    Unknown,
    RestartRequired,
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidLimit => "frame byte limit must be a positive safe integer",
            Self::TooLarge => "MCP proxy frame exceeds byte limit",
            Self::InvalidJson => "Invalid MCP proxy JSON",
            Self::InvalidFrame => "Invalid MCP proxy frame",
            Self::InvalidIdentity => "Invalid MCP proxy private key",
            Self::InvalidProof => "Invalid MCP proxy identity proof",
            Self::OriginMismatch => "Unexpected MCP proxy server origin",
            Self::InvalidActivation => "Invalid mcp-proxy activation",
            Self::InvalidSettings => "Invalid managed MCP configuration",
            Self::InvalidCredentials => "Invalid MCP credentials document",
            Self::StorageUnavailable => "Local MCP storage unavailable",
            Self::StorageTimeout => "Local MCP storage lock deadline",
            Self::StorageConflict => "Local MCP storage ownership changed",
            Self::StoragePermission => "Local MCP storage is not private",
            Self::Downstream => "Local MCP operation failed",
            Self::Cancelled => "Local MCP operation cancelled",
            Self::Network => "MCP connection unavailable",
            Self::UnsupportedProtocol => "MCP protocol negotiation unavailable",
            Self::Unavailable => "MCP service is unavailable",
            Self::Unknown => "MCP invocation interrupted; outcome unknown",
            Self::RestartRequired => "Restart the local MCP service to apply credential policy",
        })
    }
}
impl std::error::Error for RuntimeError {}

#[cfg(test)]
mod tests;
