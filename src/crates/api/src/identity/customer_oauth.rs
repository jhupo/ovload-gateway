//! Browser-bound OAuth start and callback; credentials never enter redirects.
use super::{
    extract::IdentityRequest,
    wire::{self, IdentityHttpError},
};
use crate::auth::SessionState;
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, Path, Query, State,
        rejection::{ExtensionRejection, JsonRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use ovload_admin::model::{
    identity_access::{IdentityAudience, IdentityError},
    identity_lifecycle::{CustomerOAuthCompletion, StartCustomerOAuth},
};
use secrecy::SecretString;
use serde::Deserialize;
use std::net::SocketAddr;
pub(super) fn router<S: SessionState + Clone + Send + Sync + 'static>(
    audience: IdentityAudience,
) -> Router<S> {
    if audience == IdentityAudience::Management {
        return Router::new();
    }
    Router::new()
        .route("/auth/oauth/{provider}/start", post(start::<S>))
        .route("/auth/oauth/{provider}/callback", get(callback::<S>))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    invitation_code: Option<String>,
    email: Option<String>,
    display_name: Option<String>,
    consent: Option<ovload_admin::model::legal::ConsentSubmission>,
    return_to: Option<String>,
}
#[derive(Deserialize)]
struct Callback {
    state: String,
    code: String,
}
async fn start<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    Path(provider): Path<String>,
    peer: Result<ConnectInfo<SocketAddr>, ExtensionRejection>,
    payload: Result<Json<Start>, JsonRejection>,
) -> Result<Response, IdentityHttpError> {
    request.verify_human(&state).await?;
    let Json(value) = payload.map_err(|_| request.error(IdentityError::Invalid))?;
    let return_to = value
        .return_to
        .as_deref()
        .map(customer_return_path)
        .transpose()
        .map_err(|e| request.error(e))?;
    let (url, browser) = state
        .admin_services()
        .identity_lifecycle()
        .begin_oauth(
            StartCustomerOAuth {
                provider,
                email: value.email,
                display_name: value.display_name,
                consent: value.consent,
                invitation_code: value.invitation_code,
                return_to,
            },
            peer.map_err(|_| request.error(IdentityError::Unavailable))?
                .0
                .ip(),
        )
        .await
        .map_err(|e| request.error(e))?;
    Ok((
        [(
            header::SET_COOKIE,
            format!(
                "__Host-ovload_oauth={browser}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=600"
            ),
        )],
        Json(serde_json::json!({"authorization_url":url})),
    )
        .into_response())
}
async fn callback<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    Path(provider): Path<String>,
    headers: HeaderMap,
    query: Result<Query<Callback>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let Query(value) = query.map_err(|_| request.error(IdentityError::Invalid))?;
    let cookies = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| request.error(IdentityError::Unauthorized))?;
    let mut matching = cookies
        .split(';')
        .filter_map(|s| s.trim().strip_prefix("__Host-ovload_oauth="));
    let browser = matching
        .next()
        .ok_or_else(|| request.error(IdentityError::Unauthorized))?
        .to_owned();
    if matching.next().is_some() {
        return Err(request.error(IdentityError::Invalid));
    }
    let services = state.admin_services();
    let completion = services
        .identity_lifecycle()
        .complete_oauth(
            value.state,
            browser,
            provider,
            SecretString::from(value.code),
            services.identity(),
        )
        .await
        .map_err(|e| request.error(e))?;
    let (mut response, path) = match completion {
        CustomerOAuthCompletion::SignedIn { grant, return_to } => (
            wire::grant_response(&request, &grant)?,
            return_to.unwrap_or_else(|| "/user/dashboard".into()),
        ),
        CustomerOAuthCompletion::VerifyEmail => (
            StatusCode::SEE_OTHER.into_response(),
            "/sign-up#verify-email".into(),
        ),
        CustomerOAuthCompletion::AgreementChanged {
            return_to,
            registration,
            invitation_code,
        } => {
            let page = if registration { "/sign-up" } else { "/sign-in" };
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("agreementChanged", "true");
            if let Some(path) = return_to {
                query.append_pair("returnTo", &path);
            }
            if let Some(code) = invitation_code.filter(|_| registration) {
                query.append_pair("ref", &code);
            }
            (
                StatusCode::SEE_OTHER.into_response(),
                format!("{page}?{}", query.finish()),
            )
        }
    };
    *response.status_mut() = StatusCode::SEE_OTHER;
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&path).map_err(|_| request.error(IdentityError::Unavailable))?,
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        axum::http::HeaderValue::from_static(
            "__Host-ovload_oauth=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0",
        ),
    );
    // Session data is retrieved through the protected session route after navigation.
    *response.body_mut() = axum::body::Body::empty();
    Ok(response)
}

fn customer_return_path(value: &str) -> Result<String, IdentityError> {
    if value.len() > 2048
        || !value.starts_with('/')
        || value.starts_with("//")
        || value.bytes().any(|b| b <= b' ' || b == b'\\' || b == 127)
    {
        return Err(IdentityError::Invalid);
    }
    let origin =
        url::Url::parse("https://workspace.invalid").map_err(|_| IdentityError::Unavailable)?;
    let target = origin.join(value).map_err(|_| IdentityError::Invalid)?;
    if target.origin() != origin.origin()
        || !(target.path() == "/user" || target.path().starts_with("/user/"))
    {
        return Err(IdentityError::Invalid);
    }
    Ok(target[url::Position::BeforePath..].to_string())
}

#[cfg(test)]
mod tests {
    use super::customer_return_path;

    #[test]
    fn preserves_the_customer_path_query_and_fragment() {
        let path = "/user/usage?model=example#requests";
        assert_eq!(customer_return_path(path).unwrap(), path);
    }

    #[test]
    fn rejects_destinations_outside_the_customer_workspace() {
        assert!(customer_return_path("/accounts").is_err());
        assert!(customer_return_path("/user/../accounts").is_err());
        assert!(customer_return_path("https://workspace.invalid/user/usage").is_err());
    }
}
