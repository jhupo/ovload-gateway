use super::*;

pub(super) async fn catalog(
    pool: &PgPool,
    actor: IdentityManagementActor,
) -> IdentityResult<ManagedCatalog> {
    let mut tx = management_tx(pool, actor).await?;
    let revision: i64 =
        sqlx::query_scalar("select revision from legal_catalog_state where singleton for share")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    let rows = sqlx::query(
        "select d.slug,d.category,d.position,d.current_release_id,r.version,
                f.revision as draft_revision,f.content
         from legal_documents d
         left join legal_document_releases r on r.id=d.current_release_id
         left join legal_document_drafts f on f.slug=d.slug
         order by d.position,d.slug",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let slug: String = row.try_get("slug").map_err(db_error)?;
        let revision: Option<i64> = row.try_get("draft_revision").map_err(db_error)?;
        let draft = revision
            .map(|revision| -> IdentityResult<_> {
                let Json(draft): Json<DraftInput> = row.try_get("content").map_err(db_error)?;
                Ok(LegalDraft {
                    revision: convert_revision(revision)?,
                    draft,
                })
            })
            .transpose()?;
        items.push(ManagedDocument {
            slug,
            category: if let Some(value) = &draft {
                value.draft.category.clone()
            } else {
                row.try_get("category").map_err(db_error)?
            },
            position: if let Some(value) = &draft {
                value.draft.position
            } else {
                row.try_get("position").map_err(db_error)?
            },
            current_release_id: row.try_get("current_release_id").map_err(db_error)?,
            current_version: row.try_get("version").map_err(db_error)?,
            draft,
        });
    }
    let required_slugs = sqlx::query_scalar(
        "select i.slug from legal_catalog_state c
         join legal_consent_set_items i on i.set_id=c.consent_set_id
         where c.singleton order by i.position",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(ManagedCatalog {
        revision: convert_revision(revision)?,
        required_slugs,
        items,
    })
}

pub(super) async fn save_draft(
    pool: &PgPool,
    actor: IdentityManagementActor,
    slug: String,
    revision: u64,
    draft: DraftInput,
) -> IdentityResult<LegalDraft> {
    let mut tx = management_tx(pool, actor).await?;
    lock_catalog(&mut tx).await?;
    let current = current_draft_revision(&mut tx, &slug).await?;
    if revision != current {
        return Err(IdentityError::Conflict);
    }
    let exists: bool =
        sqlx::query_scalar("select exists(select 1 from legal_documents where slug=$1)")
            .bind(&slug)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    if !exists {
        let count: i64 = sqlx::query_scalar("select count(*) from legal_documents")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if count >= MAX_DOCUMENTS as i64 {
            return Err(IdentityError::Invalid);
        }
        sqlx::query("insert into legal_documents (slug,category,position) values($1,$2,$3)")
            .bind(&slug)
            .bind(&draft.category)
            .bind(draft.position)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    let new_revision: i64 = sqlx::query_scalar(
        "insert into legal_document_drafts (slug,revision,content,updated_by)
         values ($1,nextval('legal_draft_revision'),$2,$3)
         on conflict (slug) do update set revision=excluded.revision,content=excluded.content,
            updated_by=excluded.updated_by,updated_at=clock_timestamp()
         returning revision",
    )
    .bind(slug)
    .bind(Json(&draft))
    .bind(actor.principal_id.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(LegalDraft {
        revision: convert_revision(new_revision)?,
        draft,
    })
}

pub(super) async fn discard_draft(
    pool: &PgPool,
    actor: IdentityManagementActor,
    slug: &str,
    revision: u64,
) -> IdentityResult<()> {
    let mut tx = management_tx(pool, actor).await?;
    lock_catalog(&mut tx).await?;
    let current = current_draft_revision(&mut tx, slug).await?;
    if current == 0 {
        return Err(IdentityError::NotFound);
    }
    if revision != current {
        return Err(IdentityError::Conflict);
    }
    sqlx::query("delete from legal_document_drafts where slug=$1")
        .bind(slug)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("delete from legal_documents where slug=$1 and current_release_id is null")
        .bind(slug)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

pub(super) async fn acceptances(
    pool: &PgPool,
    actor: IdentityManagementActor,
    cursor: Option<Uuid>,
) -> IdentityResult<ConsentEvidencePage> {
    const PAGE_SIZE: usize = 50;
    let mut tx = management_tx(pool, actor).await?;
    let cursor_bound = if let Some(id) = cursor {
        let accepted: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "select accepted_at from legal_consent_acceptances where attempt_id=$1
             union all select accepted_at from identity_agreement_acceptances where id=$1 limit 1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(IdentityError::Invalid)?;
        Some(accepted)
    } else {
        None
    };

    let rows = sqlx::query(
        "select * from (
           (select attempt_id as id,user_id,accepted_at,locale,channel as event,set_id,
                   null::bigint as legacy_revision
            from legal_consent_acceptances
            where $1::timestamptz is null or (accepted_at,attempt_id) < ($1,$2::uuid)
            order by accepted_at desc,attempt_id desc limit $3)
           union all
           (select id,user_id,accepted_at,null,event,null,revision
            from identity_agreement_acceptances
            where $1::timestamptz is null or (accepted_at,id) < ($1,$2::uuid)
            order by accepted_at desc,id desc limit $3)
         ) e order by accepted_at desc,id desc limit $3",
    )
    .bind(cursor_bound)
    .bind(cursor)
    .bind((PAGE_SIZE + 1) as i64)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    let mut items = Vec::with_capacity(rows.len().min(PAGE_SIZE));
    for row in rows.iter().take(PAGE_SIZE) {
        let revision: Option<i64> = row.try_get("legacy_revision").map_err(db_error)?;
        items.push(ConsentEvidence {
            id: row.try_get("id").map_err(db_error)?,
            user_id: row.try_get("user_id").map_err(db_error)?,
            set_id: row.try_get("set_id").map_err(db_error)?,
            locale: row.try_get("locale").map_err(db_error)?,
            event: row.try_get("event").map_err(db_error)?,
            accepted_at: row.try_get("accepted_at").map_err(db_error)?,
            legacy_revision: revision.map(convert_revision).transpose()?,
        });
    }
    let next_cursor = if rows.len() > PAGE_SIZE {
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(ConsentEvidencePage { items, next_cursor })
}

pub(super) async fn lock_catalog(tx: &mut Transaction<'_, Postgres>) -> IdentityResult<i64> {
    sqlx::query_scalar("select revision from legal_catalog_state where singleton for update")
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)
}

pub(super) async fn current_draft_revision(
    tx: &mut Transaction<'_, Postgres>,
    slug: &str,
) -> IdentityResult<u64> {
    let revision: Option<i64> =
        sqlx::query_scalar("select revision from legal_document_drafts where slug=$1")
            .bind(slug)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_error)?;
    revision.map_or(Ok(0), convert_revision)
}

pub(super) fn convert_revision(revision: i64) -> IdentityResult<u64> {
    u64::try_from(revision).map_err(|_| IdentityError::Unavailable)
}
