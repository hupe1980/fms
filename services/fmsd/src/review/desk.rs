//! Serve the checked-in production bundle without a build-time Node dependency.
use super::model::Review;
use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::Html,
};
use std::sync::Arc;

pub async fn shell() -> Html<&'static str> {
    Html(include_str!("../../../../web/desk/dist/index.html"))
}

pub async fn incident(State(review): State<Arc<Review>>, Path(id): Path<String>) -> Result<Html<&'static str>, StatusCode> {
    review.find(&id).ok_or(StatusCode::NOT_FOUND)?;
    Ok(shell().await)
}

pub async fn asset(Path(file): Path<String>) -> Result<([(header::HeaderName, &'static str); 1], &'static [u8]), StatusCode> {
    let (mime, bytes): (_, &[u8]) = match file.as_str() {
        "desk.js" => ("text/javascript", include_bytes!("../../../../web/desk/dist/assets/desk.js")),
        "desk.css" => ("text/css", include_bytes!("../../../../web/desk/dist/assets/desk.css")),
        "geist-latin-wght-normal.woff2" => ("font/woff2", include_bytes!("../../../../web/desk/dist/assets/geist-latin-wght-normal.woff2")),
        "licenses.txt" => ("text/plain", include_bytes!("../../../../web/desk/dist/assets/licenses.txt")),
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(([(header::CONTENT_TYPE, mime)], bytes))
}
