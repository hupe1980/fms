//! Serve one accepted TLS connection within bounds: a peer that opens connections and stays
//! silent costs neither memory without end nor the listener.
use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use hyper_util::service::TowerToHyperService;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

/// The most connections one listener serves at a time; further ones wait in the backlog.
pub(crate) const MAX_CONNECTIONS: usize = 256;
/// How long a peer may take to send its request headers.
const HEADERS: Duration = Duration::from_secs(10);
/// How long running requests may take to finish once a connection is asked to close.
const DRAIN: Duration = Duration::from_secs(10);

/// Serve `routes` on `io`. After `limit` the connection finishes its open requests and closes,
/// so the peer reconnects instead of losing an answer.
pub(crate) async fn serve<I>(io: I, routes: Router, limit: Option<Duration>) -> Result<(), String>
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut builder = auto::Builder::new(TokioExecutor::new());
    builder.http1().timer(TokioTimer::new()).header_read_timeout(HEADERS);
    builder.http2().timer(TokioTimer::new()).keep_alive_interval(Duration::from_secs(20)).keep_alive_timeout(HEADERS);
    let served = builder.serve_connection(TokioIo::new(io), TowerToHyperService::new(routes));
    tokio::pin!(served);
    if let Some(limit) = limit {
        tokio::select! {
            done = served.as_mut() => return done.map_err(|e| e.to_string()),
            () = tokio::time::sleep(limit) => served.as_mut().graceful_shutdown(),
        }
        return tokio::time::timeout(DRAIN, served).await.map_err(|_| "closed with a request still open".to_owned())?.map_err(|e| e.to_string());
    }
    served.await.map_err(|e| e.to_string())
}
