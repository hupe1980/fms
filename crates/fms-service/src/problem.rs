//! RFC 9457 problem documents.
use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

/// An `application/problem+json` response, never cached. `kind` is the problem's `type` URI,
/// such as a page that explains it with an anchor per code.
pub fn problem(status: StatusCode, kind: &str, title: &str, detail: &str) -> Response {
    let body = serde_json::json!({"type": kind, "title": title, "status": status.as_u16(), "detail": detail});
    (status, [(header::CONTENT_TYPE, "application/problem+json"), (header::CACHE_CONTROL, "no-store")], body.to_string()).into_response()
}
