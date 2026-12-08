//! MCP on the service's own port: stateless Streamable HTTP at the path the caller mounts it on.
//!
//! The revisions are a decision, not the SDK's default: rmcp would agree to every revision it
//! knows, so one a later rmcp learns would be spoken without anyone choosing it. A handler
//! returns [`supported_revisions`] from `ServerHandler::supported_protocol_versions`.
//!
//! No session is held: a read-only tool needs none, a replica answers any request, and a
//! graceful shutdown drains the requests in flight. rmcp's Host and Origin allowlists are off,
//! because they admit only loopback names; mount the service behind the [`access`](crate::access)
//! gate and the caller's own Host check.

use rmcp::ServerHandler;
use rmcp::model::ProtocolVersion;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager};
use std::borrow::Cow;
use std::sync::Arc;

/// The MCP revisions spoken, newest first.
pub const REVISIONS: &[ProtocolVersion] = &[ProtocolVersion::V_2026_07_28, ProtocolVersion::V_2025_11_25];

/// [`REVISIONS`] as `ServerHandler::supported_protocol_versions` returns them.
#[must_use]
pub fn supported_revisions() -> Cow<'static, [ProtocolVersion]> {
    Cow::Borrowed(REVISIONS)
}

/// The Streamable HTTP service for one MCP server: no sessions, JSON answers.
pub fn service<S>(factory: impl Fn() -> Result<S, std::io::Error> + Send + Sync + 'static) -> StreamableHttpService<S, NeverSessionManager>
where
    S: ServerHandler + Send + 'static,
{
    let config =
        StreamableHttpServerConfig::default().with_json_response(true).with_legacy_session_mode(false).disable_allowed_hosts().disable_allowed_origins();
    StreamableHttpService::new(factory, Arc::new(NeverSessionManager::default()), config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_revisions_are_chosen_newest_first() {
        assert_eq!(supported_revisions().as_ref(), [ProtocolVersion::V_2026_07_28, ProtocolVersion::V_2025_11_25]);
    }
}
