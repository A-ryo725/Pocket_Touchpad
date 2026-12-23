//! The phone page, built into the binary.

use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../src-mobile/dist"]
struct Assets;

const CSP: &str = "default-src 'self'; connect-src 'self' ws:";

pub(super) async fn serve(uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let Some(file) = Assets::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = file.metadata.mimetype().to_string();
    let is_html = mime == "text/html";
    let headers = [
        (header::CONTENT_TYPE, mime),
        (header::CONTENT_SECURITY_POLICY, CSP.to_string()),
        // The page address carries the token.
        (header::REFERRER_POLICY, "no-referrer".to_string()),
    ];
    let mut response = (headers, file.data).into_response();
    if is_html {
        let no_cache = header::HeaderValue::from_static("no-cache");
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, no_cache);
    }
    response
}
