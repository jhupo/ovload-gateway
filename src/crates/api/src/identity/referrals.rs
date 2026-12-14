use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    routing::get,
};
use chrono::{DateTime, Utc};
use ovload_admin::model::{
    engagement::{
        ReferralCursor, ReferralHistoryKind, ReferralHistoryPage, ReferralHistoryQuery,
        ReferralRebateStatus, ReferralSummary,
    },
    identity_access::IdentityError,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{extract::IdentityRequest, wire::IdentityHttpError};
use crate::auth::SessionState;

pub(super) fn router<S: SessionState + Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/referrals/summary", get(summary::<S>))
        .route("/referrals/history/{kind}", get(history::<S>))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryQuery {
    before: Option<DateTime<Utc>>,
    before_id: Option<Uuid>,
    limit: Option<u16>,
    q: Option<String>,
    status: Option<ReferralRebateStatus>,
}

async fn summary<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
) -> Result<Json<ReferralSummary>, IdentityHttpError> {
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    state
        .admin_services()
        .site_settings()
        .referral_summary(&session)
        .await
        .map(Json)
        .map_err(|error| request.error(error))
}

async fn history<S: SessionState>(
    State(state): State<S>,
    request: IdentityRequest,
    kind: Result<Path<ReferralHistoryKind>, PathRejection>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Json<ReferralHistoryPage>, IdentityHttpError> {
    let Path(kind) = kind.map_err(|_| request.error(IdentityError::NotFound))?;
    let Query(query) = query.map_err(|_| request.error(IdentityError::Invalid))?;
    let before = match (query.before, query.before_id) {
        (Some(created_at), Some(id)) => Some(ReferralCursor { created_at, id }),
        (None, None) => None,
        _ => return Err(request.error(IdentityError::Invalid)),
    };
    let session = request
        .authenticate(state.admin_services().identity())
        .await?;
    state
        .admin_services()
        .site_settings()
        .referral_history(
            &session,
            ReferralHistoryQuery {
                kind,
                before,
                limit: query.limit.unwrap_or(50),
                search: query.q.unwrap_or_default(),
                status: query.status,
            },
        )
        .await
        .map(Json)
        .map_err(|error| request.error(error))
}
