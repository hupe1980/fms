//! What a daemon beside fms needs, and what `fmsd` is built on: [`secret`](mod@secret)s read from the
//! environment or a file, [`webhook`] signing and verification after Standard Webhooks,
//! [`ops`] probes and OpenMetrics, an append-only JSON Lines [`inbox`], an [`access`] gate,
//! a [`clock`] that can be simulated, [`shutdown`] on SIGTERM and RFC 9457 [`problem`]s.
//! Feature `mcp` adds a stateless MCP endpoint with pinned revisions; `tls` a TLS 1.3 server
//! configuration preferring post-quantum key exchange.
//!
//! It knows no fms domain type and no contract of a stack: the example `heartbeat` is a
//! complete daemon on it in under a hundred lines.
pub mod access;
pub mod clock;
pub mod inbox;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod ops;
pub mod problem;
pub mod secret;
#[cfg(feature = "tls")]
pub mod tls;
pub mod webhook;

pub use clock::Clock;
pub use ops::{Ops, shutdown};
pub use secret::{Secret, secret};

/// A boxed error: every function here explains itself in its message.
pub type Error = Box<dyn std::error::Error + Send + Sync>;
