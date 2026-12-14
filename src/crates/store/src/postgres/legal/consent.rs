//! Acceptance checks share the catalog row lock with publication.

use ovload_admin::model::{
    identity_access::{IdentityError, IdentityResult},
    legal::{ConsentChannel, ConsentDocument, ConsentPolicy, ConsentSubmission, check_consent},
};
use sqlx::{PgPool, Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

use crate::postgres::identity::db_error;

pub async fn policy(pool: &PgPool) -> IdentityResult<ConsentPolicy> {
    let row = sqlx::query(
        "select c.pending_review, c.consent_set_id,
                coalesce(jsonb_agg(jsonb_build_object(
                    'slug', i.slug, 'release_id', r.id, 'titles', r.content->'titles'
                ) order by i.position) filter (where r.id is not null), '[]') as documents
         from legal_catalog_state c
         left join legal_consent_set_items i on i.set_id=c.consent_set_id
         left join legal_document_releases r on r.id=i.release_id
         where c.singleton group by c.singleton",
    )
    .fetch_one(pool)
    .await
    .map_err(db_error)?;
    if row.try_get::<bool, _>("pending_review").map_err(db_error)? {
        return Ok(ConsentPolicy::PendingPublication);
    }
    let Some(set_id) = row
        .try_get::<Option<Uuid>, _>("consent_set_id")
        .map_err(db_error)?
    else {
        return Ok(ConsentPolicy::Disabled);
    };
    let Json(documents): Json<Vec<ConsentDocument>> = row.try_get("documents").map_err(db_error)?;
    if documents.is_empty() {
        return Err(IdentityError::Unavailable);
    }
    Ok(ConsentPolicy::Required { set_id, documents })
}

pub async fn validate(
    tx: &mut Transaction<'_, Postgres>,
    consent: Option<ConsentSubmission>,
) -> IdentityResult<Option<ConsentSubmission>> {
    let (current, pending): (Option<Uuid>, bool) = sqlx::query_as(
        "select consent_set_id, pending_review from legal_catalog_state where singleton for share",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    if pending {
        return Err(IdentityError::Unavailable);
    }
    check_consent(current, consent)?;
    Ok(consent)
}

pub async fn record(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
    attempt: Uuid,
    consent: ConsentSubmission,
    channel: ConsentChannel,
) -> IdentityResult<()> {
    sqlx::query(
        "insert into legal_consent_acceptances(attempt_id,user_id,set_id,locale,channel)
         values ($1,$2,$3,$4,$5)",
    )
    .bind(attempt)
    .bind(user)
    .bind(consent.set_id)
    .bind(consent.locale.as_str())
    .bind(channel.as_str())
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}
