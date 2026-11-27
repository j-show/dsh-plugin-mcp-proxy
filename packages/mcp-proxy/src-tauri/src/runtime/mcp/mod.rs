//! Native MCP clients; payload JSON remains lossless through protocol forwarding.
pub mod client;
pub mod codec;
mod headers;
pub mod pool;
pub mod transport;
