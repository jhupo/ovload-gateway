//! Google Gemini `/v1beta/models/{model}:{action}` 原生入站协议面

pub mod error_response;
pub mod routes;

use axum::{
    http::{Request, StatusCode, Uri, uri::PathAndQuery},
    response::Response,
};
use secrecy::SecretString;

#[derive(Clone)]
pub(crate) struct QueryKey(pub(crate) SecretString);

/// Remove the Google API system parameter before request tracing and middleware capture.
pub(crate) fn take_query_key<B>(request: &mut Request<B>) -> Result<(), Response> {
    let uri = request.uri();
    if !["/v1beta/models", "/v1/models"].iter().any(|&prefix| {
        uri.path() == prefix
            || uri
                .path()
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with('/'))
    }) {
        return Ok(());
    }
    let Some(query) = uri.query() else {
        return Ok(());
    };
    let mut params = url::form_urlencoded::parse(query.as_bytes());
    let mut keys = params.clone().filter(|(name, _)| name == "key");
    let Some((_, key)) = keys.next() else {
        return Ok(());
    };
    let invalid = || {
        error_response::google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "invalid Gemini API key parameter",
        )
    };
    if keys.next().is_some() || key.trim().is_empty() {
        return Err(invalid());
    }
    let key = QueryKey(SecretString::from(key.into_owned()));
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params.by_ref().filter(|(name, _)| name != "key"))
        .finish();
    let path = if query.is_empty() {
        uri.path().to_owned()
    } else {
        format!("{}?{}", uri.path(), query)
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(path.parse::<PathAndQuery>().map_err(|_| invalid())?);
    let clean = Uri::from_parts(parts).map_err(|_| invalid())?;
    *request.uri_mut() = clean;
    request.extensions_mut().insert(key);
    Ok(())
}
