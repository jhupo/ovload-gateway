//! Feature/page configuration and workspace visibility.

use super::{extract::IdentityRequest, wire::IdentityHttpError};
use crate::auth::SessionState;
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use ovload_admin::model::{
    identity_access::{IdentityAudience, IdentityError},
    workspace_settings::{
        ChannelStatusWindow, FeatureSettings, UpdateFeatureSettings, WorkspaceSettings,
        WorkspaceSettingsKind,
    },
};
use serde::Deserialize;

pub(super) fn router<S: SessionState + Clone + Send + Sync + 'static>(
    audience: IdentityAudience,
) -> Router<S> {
    let base = Router::new()
        .route("/channel-status", get(channel_status::<S>))
        .route("/workspace/visibility", get(workspace_visibility::<S>));
    match audience {
        IdentityAudience::Customer => base,
        IdentityAudience::Management => base
            .route(
                "/workspace/settings/features",
                get(features_get::<S>)
                    .patch(features_update::<S>)
                    .layer(DefaultBodyLimit::max(800 * 1024)),
            )
            .route(
                "/workspace/settings/pages",
                get(management_get::<S>)
                    .patch(update::<S>)
                    .layer(DefaultBodyLimit::max(256 * 1024 + 1024)),
            ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChannelStatusQuery {
    window: Option<String>,
}

async fn channel_status<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    query: Result<Query<ChannelStatusQuery>, QueryRejection>,
) -> Result<Response, IdentityHttpError> {
    let Query(query) = query.map_err(|_| request.error(IdentityError::Invalid))?;
    let window =
        ChannelStatusWindow::parse(query.window.as_deref()).map_err(|e| request.error(e))?;
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    let snapshot = state
        .admin_services()
        .site_settings()
        .channel_status(&session, window)
        .await
        .map_err(|e| request.error(e))?;
    Ok(Json(snapshot).into_response())
}

fn metadata(settings: WorkspaceSettings) -> Response {
    (
        [(header::ETAG, format!("\"{}\"", settings.revision))],
        Json(settings),
    )
        .into_response()
}

async fn workspace_visibility<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let session = match request.access {
        Some(_) => Some(
            request
                .authenticate(state.admin_services().identity())
                .await?,
        ),
        None => None,
    };
    let flags = state
        .admin_services()
        .site_settings()
        .workspace_visibility(session.as_ref())
        .await
        .map_err(|e| request.error(e))?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(flags)).into_response())
}

async fn management_get<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    let result = state
        .admin_services()
        .site_settings()
        .workspace_get(&session, WorkspaceSettingsKind::Pages)
        .await
        .map_err(|e| request.error(e))?;
    Ok(metadata(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    values: serde_json::Value,
}

async fn update<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    payload: Result<Json<Input>, JsonRejection>,
) -> Result<Response, IdentityHttpError> {
    request.require_csrf()?;
    let Json(input) = payload.map_err(|_| request.error(IdentityError::Invalid))?;
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    let result = state
        .admin_services()
        .site_settings()
        .workspace_update(
            &session,
            WorkspaceSettingsKind::Pages,
            request.revision()?,
            input.values,
        )
        .await
        .map_err(|e| request.error(e))?;
    Ok(metadata(result))
}

fn features_response(settings: FeatureSettings) -> Response {
    (
        [
            (header::ETAG, format!("\"{}\"", settings.settings.revision)),
            (header::CACHE_CONTROL, String::from("private, no-store")),
        ],
        Json(settings),
    )
        .into_response()
}

async fn features_get<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
) -> Result<Response, IdentityHttpError> {
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    state
        .admin_services()
        .application_settings()
        .feature_settings(&session, None)
        .await
        .map(features_response)
        .map_err(|error| request.error(error))
}

async fn features_update<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    payload: Result<Json<UpdateFeatureSettings>, JsonRejection>,
) -> Result<Response, IdentityHttpError> {
    request.require_csrf()?;
    let Json(update) = payload.map_err(|_| request.error(IdentityError::Invalid))?;
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    state
        .admin_services()
        .application_settings()
        .feature_settings(&session, Some((request.revision()?, update)))
        .await
        .map(features_response)
        .map_err(|error| request.error(error))
}
