use chrono::{DateTime, Utc};
use sha2::{Digest as _, Sha256};

use super::*;
use management::{convert_revision, current_draft_revision, lock_catalog};

pub(super) async fn begin(
    pool: &PgPool,
    actor: IdentityManagementActor,
    revision: u64,
    key: String,
    command: PublishLegal,
) -> IdentityResult<LegalPublication> {
    let mut tx = management_tx(pool, actor).await?;
    let current = lock_catalog(&mut tx).await?;
    let principal = actor.principal_id.as_uuid();
    let previous = sqlx::query(
        "select id,status,error,expected_revision,request from legal_publications
         where principal_id=$1 and idempotency_key=$2",
    )
    .bind(principal)
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if let Some(previous) = previous {
        let Json(request): Json<PublishLegal> = previous.try_get("request").map_err(db_error)?;
        let expected = convert_revision(previous.try_get("expected_revision").map_err(db_error)?)?;
        if expected != revision || command != request {
            return Err(IdentityError::Conflict);
        }
        return publication(&previous);
    }
    if revision != convert_revision(current)? {
        return Err(IdentityError::Conflict);
    }
    let consent_releases =
        required_releases(&mut tx, &command.required_slugs, &command.drafts).await?;
    let pending: bool =
        sqlx::query_scalar("select pending_review from legal_catalog_state where singleton")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    if pending && command.required_slugs.is_empty() {
        return Err(IdentityError::Invalid);
    }
    let mut drafts = Vec::with_capacity(command.drafts.len());
    for requested in &command.drafts {
        let row = sqlx::query("select revision, content from legal_document_drafts where slug=$1")
            .bind(&requested.slug)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(IdentityError::Conflict)?;
        let actual = convert_revision(row.try_get("revision").map_err(db_error)?)?;
        if actual != requested.revision {
            return Err(IdentityError::Conflict);
        }
        let Json(content): Json<DraftInput> = row.try_get("content").map_err(db_error)?;
        let already_used: bool = sqlx::query_scalar(
            "select exists(select 1 from legal_document_releases where slug=$1 and version=$2)",
        )
        .bind(&requested.slug)
        .bind(&content.version)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if already_used {
            return Err(IdentityError::Conflict);
        }
        drafts.push(FrozenDraft {
            slug: requested.slug.clone(),
            revision: actual,
            content,
        });
    }
    let id = Uuid::now_v7();
    let no_changes = drafts.is_empty() && consent_releases == existing_releases(&mut tx).await?;
    let status = if no_changes { "published" } else { "pending" };
    sqlx::query(
        "insert into legal_publications(id,principal_id,idempotency_key,expected_revision,request,frozen_drafts,status)
         values ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(principal)
    .bind(key)
    .bind(current)
    .bind(Json(command))
    .bind(Json(drafts))
    .bind(status)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(LegalPublication {
        id,
        status: status.to_owned(),
        error: None,
    })
}

pub(super) async fn status(
    pool: &PgPool,
    actor: IdentityManagementActor,
    id: Uuid,
) -> IdentityResult<LegalPublication> {
    let mut tx = management_tx(pool, actor).await?;
    let row = sqlx::query("select id,status,error from legal_publications where id=$1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(IdentityError::NotFound)?;
    tx.commit().await.map_err(db_error)?;
    publication(&row)
}

pub(super) async fn claim(pool: &PgPool) -> IdentityResult<Option<LegalPublishJob>> {
    sqlx::query(
        "update legal_publications set status='failed',error='rendering_interrupted',lease_id=null,lease_until=null
         where status='rendering' and lease_until < clock_timestamp() and attempts=3",
    )
    .execute(pool)
    .await
    .map_err(db_error)?;
    let lease = Uuid::now_v7();
    let row = sqlx::query(
        "with job as (
            select id from legal_publications
            where attempts < 3 and (status='pending' or (status='rendering' and lease_until < clock_timestamp()))
            order by created_at,id limit 1 for update skip locked
         )
         update legal_publications p set status='rendering', lease_id=$1,
            lease_until=clock_timestamp()+interval '3 minutes', attempts=attempts+1
         from job where p.id=job.id returning p.id,p.frozen_drafts,statement_timestamp() as effective_at",
    )
    .bind(lease)
    .fetch_optional(pool)
    .await
    .map_err(db_error)?;
    let Some(row) = row else { return Ok(None) };
    let Json(drafts): Json<Vec<FrozenDraft>> = row.try_get("frozen_drafts").map_err(db_error)?;
    Ok(Some(LegalPublishJob {
        id: row.try_get("id").map_err(db_error)?,
        lease,
        effective_at: row.try_get("effective_at").map_err(db_error)?,
        drafts,
    }))
}

pub(super) async fn publish(
    pool: &PgPool,
    job: &LegalPublishJob,
    artifacts: Vec<LegalArtifact>,
) -> IdentityResult<()> {
    if artifacts.len() != job.drafts.len() {
        return Err(IdentityError::Invalid);
    }
    let mut tx = pool.begin().await.map_err(db_error)?;
    let revision = lock_catalog(&mut tx).await?;
    let row = sqlx::query(
        "select expected_revision,principal_id,request from legal_publications
         where id=$1 and lease_id=$2 and status='rendering' and lease_until > clock_timestamp() for update",
    )
    .bind(job.id)
    .bind(job.lease)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?
    .ok_or(IdentityError::Conflict)?;
    if row
        .try_get::<i64, _>("expected_revision")
        .map_err(db_error)?
        != revision
    {
        return Err(IdentityError::Conflict);
    }
    let principal: Uuid = row.try_get("principal_id").map_err(db_error)?;
    let Json(request): Json<PublishLegal> = row.try_get("request").map_err(db_error)?;
    for (draft, artifact) in job.drafts.iter().zip(artifacts) {
        if draft.slug != artifact.slug
            || current_draft_revision(&mut tx, &draft.slug).await? != draft.revision
        {
            return Err(IdentityError::Conflict);
        }
        store_release(&mut tx, principal, job.effective_at, draft, artifact).await?;
    }
    let consent = required_releases(&mut tx, &request.required_slugs, &[]).await?;
    if consent != existing_releases(&mut tx).await? {
        replace_consent_set(&mut tx, consent).await?;
    }
    sqlx::query(
        "update legal_catalog_state set revision=revision+1,pending_review=false where singleton",
    )
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("update legal_publications set status='published',lease_id=null,lease_until=null where id=$1")
        .bind(job.id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

pub(super) async fn fail(
    pool: &PgPool,
    job: &LegalPublishJob,
    reason: &'static str,
) -> IdentityResult<()> {
    sqlx::query(
        "update legal_publications set status='failed',error=$3,lease_id=null,lease_until=null
         where id=$1 and lease_id=$2 and status='rendering'",
    )
    .bind(job.id)
    .bind(job.lease)
    .bind(reason)
    .execute(pool)
    .await
    .map_err(db_error)?;
    Ok(())
}

async fn store_release(
    tx: &mut Transaction<'_, Postgres>,
    principal: Uuid,
    effective_at: DateTime<Utc>,
    draft: &FrozenDraft,
    artifact: LegalArtifact,
) -> IdentityResult<()> {
    let release_id = Uuid::now_v7();
    let content = draft.content.clone().into_content();
    let canonical = serde_json::to_vec(&content).map_err(|_| IdentityError::Unavailable)?;
    sqlx::query(
        "insert into legal_document_releases
            (id,slug,category,version,content,content_sha256,search_text,published_by,effective_at)
         values($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(release_id)
    .bind(&draft.slug)
    .bind(&draft.content.category)
    .bind(&content.version)
    .bind(Json(&content))
    .bind(Sha256::digest(canonical).as_slice())
    .bind(Json(artifact.search))
    .bind(principal)
    .bind(effective_at)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    for locale in [LegalLocale::Zh, LegalLocale::En] {
        let bytes = artifact.pdfs.get(locale);
        if bytes.len() > MAX_PDF_BYTES || !bytes.starts_with(b"%PDF-") {
            return Err(IdentityError::Invalid);
        }
        sqlx::query("insert into legal_release_pdfs(release_id,locale,pdf_bytes,sha256) values($1,$2,$3,$4)")
            .bind(release_id)
            .bind(locale.as_str())
            .bind(bytes.as_slice())
            .bind(Sha256::digest(bytes).as_slice())
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    sqlx::query(
        "update legal_documents set current_release_id=$2,category=$3,position=$4 where slug=$1",
    )
    .bind(&draft.slug)
    .bind(release_id)
    .bind(&draft.content.category)
    .bind(draft.content.position)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    sqlx::query("delete from legal_document_drafts where slug=$1")
        .bind(&draft.slug)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

async fn required_releases(
    tx: &mut Transaction<'_, Postgres>,
    slugs: &[String],
    drafts: &[PublishDraft],
) -> IdentityResult<Vec<(String, Uuid)>> {
    let mut releases = Vec::with_capacity(slugs.len());
    for slug in slugs {
        if drafts.iter().any(|draft| draft.slug == *slug) {
            // The yet-unpublished version is validated independently when its draft is frozen.
            releases.push((slug.clone(), Uuid::nil()));
        } else {
            let release_id: Uuid = sqlx::query_scalar(
                "select current_release_id from legal_documents where slug=$1 and current_release_id is not null",
            )
            .bind(slug)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?
            .ok_or(IdentityError::Invalid)?;
            releases.push((slug.clone(), release_id));
        }
    }
    Ok(releases)
}

async fn existing_releases(
    tx: &mut Transaction<'_, Postgres>,
) -> IdentityResult<Vec<(String, Uuid)>> {
    sqlx::query_as(
        "select i.slug,i.release_id from legal_catalog_state c
         join legal_consent_set_items i on i.set_id=c.consent_set_id
         where c.singleton order by i.position",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)
}

async fn replace_consent_set(
    tx: &mut Transaction<'_, Postgres>,
    releases: Vec<(String, Uuid)>,
) -> IdentityResult<()> {
    let mut id = None;
    if !releases.is_empty() {
        let set_id = Uuid::now_v7();
        sqlx::query("insert into legal_consent_sets(id) values ($1)")
            .bind(set_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        for (position, (slug, release_id)) in releases.into_iter().enumerate() {
            sqlx::query("insert into legal_consent_set_items(set_id,position,slug,release_id) values ($1,$2,$3,$4)")
                .bind(set_id)
                .bind(position as i32)
                .bind(slug)
                .bind(release_id)
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
        }
        id = Some(set_id);
    }
    sqlx::query("update legal_catalog_state set consent_set_id=$1 where singleton")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

fn publication(row: &PgRow) -> IdentityResult<LegalPublication> {
    Ok(LegalPublication {
        id: row.try_get("id").map_err(db_error)?,
        status: row.try_get("status").map_err(db_error)?,
        error: row.try_get("error").map_err(db_error)?,
    })
}
