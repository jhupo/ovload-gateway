//! The published legal reader and permission-scoped editorial API.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::Body,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use ovload_admin::{
    model::{
        identity_access::{
            IdentityAudience, IdentityError, IdentityManagementActor, IdentityOwner,
        },
        legal::*,
    },
    ports::legal::LegalStore,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::{extract::IdentityRequest, wire::IdentityHttpError};
use crate::auth::SessionState;

pub(super) fn router<S: SessionState + Clone + Send + Sync + 'static>(
    audience: IdentityAudience,
) -> Router<S> {
    match audience {
        IdentityAudience::Customer => Router::new()
            .route("/legal/documents", get(directory::<S>))
            .route("/legal/documents/{slug}/versions", get(history::<S>))
            .route("/legal/documents/{slug}/versions/{id}", get(release::<S>))
            .route("/legal/documents/{slug}/versions/{id}/pdf", get(pdf::<S>))
            .route("/legal/search-index", get(search::<S>)),
        IdentityAudience::Management => Router::new()
            .route("/legal/documents", get(catalog::<S>))
            .route(
                "/legal/documents/{slug}/draft",
                put(save_draft::<S>)
                    .delete(discard_draft::<S>)
                    .layer(DefaultBodyLimit::max(2 * 1024 * 1024)),
            )
            .route("/legal/publications", post(begin_publication::<S>))
            .route("/legal/publications/{id}", get(publication::<S>))
            .route("/legal/acceptances", get(acceptances::<S>)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocaleQuery {
    lang: Option<LegalLocale>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    lang: Option<LegalLocale>,
    cursor: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorQuery {
    cursor: Option<Uuid>,
}

async fn directory<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    headers: HeaderMap,
    input: Result<Query<LocaleQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let locale = input
        .map_err(|_| request.error(IdentityError::Invalid))?
        .lang
        .unwrap_or(LegalLocale::Zh);
    let data = store(&state, &request)?
        .directory(locale)
        .await
        .map_err(|error| request.error(error))?;
    cached_json(data, &headers, false, &request)
}

async fn history<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    headers: HeaderMap,
    slug: Result<Path<String>, PathRejection>,
    input: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let Path(slug) = slug.map_err(|_| request.error(IdentityError::NotFound))?;
    check_slug(&request, &slug)?;
    let Query(input) = input.map_err(|_| request.error(IdentityError::Invalid))?;
    let data = store(&state, &request)?
        .history(&slug, input.lang.unwrap_or(LegalLocale::Zh), input.cursor)
        .await
        .map_err(|error| request.error(error))?;
    cached_json(data, &headers, false, &request)
}

async fn release<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    headers: HeaderMap,
    path: Result<Path<(String, Uuid)>, PathRejection>,
    input: Result<Query<LocaleQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let Path((slug, id)) = path.map_err(|_| request.error(IdentityError::NotFound))?;
    check_slug(&request, &slug)?;
    let locale = input
        .map_err(|_| request.error(IdentityError::Invalid))?
        .lang
        .unwrap_or(LegalLocale::Zh);
    let data = store(&state, &request)?
        .release(&slug, id, locale)
        .await
        .map_err(|error| request.error(error))?;
    cached_json(data, &headers, true, &request)
}

async fn pdf<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    headers: HeaderMap,
    path: Result<Path<(String, Uuid)>, PathRejection>,
    input: Result<Query<LocaleQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let Path((slug, id)) = path.map_err(|_| request.error(IdentityError::NotFound))?;
    check_slug(&request, &slug)?;
    let locale = input
        .map_err(|_| request.error(IdentityError::Invalid))?
        .lang
        .unwrap_or(LegalLocale::Zh);
    let data = store(&state, &request)?
        .pdf(&slug, id, locale)
        .await
        .map_err(|error| request.error(error))?;
    let attachment = format!(
        "attachment; filename=\"ovload-{slug}-{}-{}.pdf\"",
        data.version,
        locale.as_str()
    )
    .parse()
    .map_err(|_| request.error(IdentityError::Unavailable))?;
    let mut response = cached_response(
        data.bytes,
        data.sha256,
        &headers,
        true,
        "application/pdf",
        &request,
    )?;
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, attachment);
    Ok(response)
}

async fn search<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    headers: HeaderMap,
    input: Result<Query<LocaleQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let locale = input
        .map_err(|_| request.error(IdentityError::Invalid))?
        .lang
        .unwrap_or(LegalLocale::Zh);
    let data = store(&state, &request)?
        .search(locale)
        .await
        .map_err(|error| request.error(error))?;
    cached_json(data, &headers, false, &request)
}

async fn catalog<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let actor = management_actor(&state, &request).await?;
    let data = store(&state, &request)?
        .catalog(actor)
        .await
        .map_err(|error| request.error(error))?;
    revision_response(data.revision, data, &request)
}

async fn save_draft<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    slug: Result<Path<String>, PathRejection>,
    input: Result<Json<DraftInput>, JsonRejection>,
) -> Result<Response, IdentityHttpError> {
    request.require_csrf()?;
    let actor = management_actor(&state, &request).await?;
    let Path(slug) = slug.map_err(|_| request.error(IdentityError::Invalid))?;
    if !valid_slug(&slug) {
        return Err(request.error(IdentityError::Invalid));
    }
    let Json(draft) = input.map_err(|_| request.error(IdentityError::Invalid))?;
    draft.validate().map_err(|error| request.error(error))?;
    let revision = if request.if_match()? == "\"0\"" {
        0
    } else {
        request.revision()?
    };
    let data = store(&state, &request)?
        .save_draft(actor, slug, revision, draft)
        .await
        .map_err(|error| request.error(error))?;
    revision_response(data.revision, data, &request)
}

async fn discard_draft<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    slug: Result<Path<String>, PathRejection>,
) -> Result<StatusCode, IdentityHttpError> {
    request.require_csrf()?;
    let actor = management_actor(&state, &request).await?;
    let Path(slug) = slug.map_err(|_| request.error(IdentityError::Invalid))?;
    check_slug(&request, &slug)?;
    store(&state, &request)?
        .discard_draft(actor, &slug, request.revision()?)
        .await
        .map_err(|error| request.error(error))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn begin_publication<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    input: Result<Json<PublishLegal>, JsonRejection>,
) -> Result<Response, IdentityHttpError> {
    request.require_csrf()?;
    let actor = management_actor(&state, &request).await?;
    let Json(command) = input.map_err(|_| request.error(IdentityError::Invalid))?;
    command.validate().map_err(|error| request.error(error))?;
    let key = request.idempotency_key()?;
    if key.len() > 128
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(request.error(IdentityError::Invalid));
    }
    let data = store(&state, &request)?
        .begin_publication(actor, request.revision()?, key, command)
        .await
        .map_err(|error| request.error(error))?;
    Ok((StatusCode::ACCEPTED, Json(data)).into_response())
}

async fn publication<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, IdentityHttpError> {
    let actor = management_actor(&state, &request).await?;
    let Path(id) = id.map_err(|_| request.error(IdentityError::Invalid))?;
    let data = store(&state, &request)?
        .publication(actor, id)
        .await
        .map_err(|error| request.error(error))?;
    Ok(Json(data).into_response())
}

async fn acceptances<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    input: Result<Query<CursorQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let actor = management_actor(&state, &request).await?;
    let Query(input) = input.map_err(|_| request.error(IdentityError::Invalid))?;
    let data = store(&state, &request)?
        .acceptances(actor, input.cursor)
        .await
        .map_err(|error| request.error(error))?;
    Ok(Json(data).into_response())
}

fn store<S: SessionState>(
    state: &S,
    request: &IdentityRequest,
) -> Result<Arc<dyn LegalStore>, IdentityHttpError> {
    state
        .admin_services()
        .legal()
        .ok_or_else(|| request.error(IdentityError::Unavailable))
}

async fn management_actor<S: SessionState>(
    state: &S,
    request: &IdentityRequest,
) -> Result<IdentityManagementActor, IdentityHttpError> {
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    let IdentityOwner::Management(principal_id) = session.owner else {
        return Err(request.error(IdentityError::Forbidden));
    };
    Ok(IdentityManagementActor {
        principal_id,
        session_id: session.id,
        authority_generation: session.authority_generation,
    })
}

fn check_slug(request: &IdentityRequest, value: &str) -> Result<(), IdentityHttpError> {
    if valid_slug(value) {
        Ok(())
    } else {
        Err(request.error(IdentityError::NotFound))
    }
}

fn revision_response(
    revision: u64,
    value: impl Serialize,
    request: &IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let mut response = Json(value).into_response();
    response.headers_mut().insert(
        header::ETAG,
        format!("\"{revision}\"")
            .parse()
            .map_err(|_| request.error(IdentityError::Unavailable))?,
    );
    Ok(response)
}

fn cached_json(
    value: impl Serialize,
    headers: &HeaderMap,
    immutable: bool,
    request: &IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let bytes =
        serde_json::to_vec(&value).map_err(|_| request.error(IdentityError::Unavailable))?;
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    cached_response(
        bytes,
        sha256,
        headers,
        immutable,
        "application/json",
        request,
    )
}

fn cached_response(
    bytes: Vec<u8>,
    sha256: String,
    headers: &HeaderMap,
    immutable: bool,
    content_type: &'static str,
    request: &IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let etag = format!("\"{sha256}\"");
    let unchanged = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|value| value == "*" || value.trim_start_matches("W/") == etag);
    let mut response = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut response = Response::new(Body::from(bytes));
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        response
    };
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::ETAG,
        etag.parse()
            .map_err(|_| request.error(IdentityError::Unavailable))?,
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "public, max-age=0, must-revalidate"
        }),
    );
    Ok(response)
}
