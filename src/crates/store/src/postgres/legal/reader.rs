use super::*;

const SUMMARY: &str =
    "r.slug, r.category, r.id as release_id, r.version, r.published_at, r.effective_at";
const PAGE_SIZE: i64 = 20;

pub(super) async fn directory(
    pool: &PgPool,
    locale: LegalLocale,
) -> IdentityResult<LegalDirectory> {
    let mut tx = snapshot(pool).await?;
    let revision = read_revision(&mut tx).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "select {SUMMARY}, r.content->'titles'->>$1 as title
         from legal_documents d join legal_document_releases r on r.id=d.current_release_id
         order by d.position, d.slug"
    )))
    .bind(locale.as_str())
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let items = rows.iter().map(summary).collect::<IdentityResult<_>>()?;
    tx.commit().await.map_err(db_error)?;
    Ok(LegalDirectory { revision, items })
}

pub(super) async fn search(pool: &PgPool, locale: LegalLocale) -> IdentityResult<LegalSearchIndex> {
    let mut tx = snapshot(pool).await?;
    let revision = read_revision(&mut tx).await?;
    let rows = sqlx::query(
        "select r.id, r.slug, r.content, r.search_text->$1 as search_text
         from legal_documents d join legal_document_releases r on r.id=d.current_release_id
         order by d.position, d.slug",
    )
    .bind(locale.as_str())
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let mut items = Vec::new();
    for row in rows {
        let slug: String = row.try_get("slug").map_err(db_error)?;
        let release_id: Uuid = row.try_get("id").map_err(db_error)?;
        let Json(content): Json<DraftContent> = row.try_get("content").map_err(db_error)?;
        let Json(texts): Json<Vec<String>> = row.try_get("search_text").map_err(db_error)?;
        if content.sections.len() != texts.len() {
            return Err(IdentityError::Unavailable);
        }
        let title = content.titles.get(locale);
        items.extend(
            content
                .sections
                .into_iter()
                .zip(texts)
                .map(|(section, text)| LegalSearchEntry {
                    slug: slug.clone(),
                    release_id,
                    title: title.clone(),
                    section_id: section.id,
                    section_title: section.titles.get(locale).clone(),
                    text,
                }),
        );
    }
    tx.commit().await.map_err(db_error)?;
    Ok(LegalSearchIndex { revision, items })
}

pub(super) async fn history(
    pool: &PgPool,
    slug: &str,
    locale: LegalLocale,
    cursor: Option<Uuid>,
) -> IdentityResult<LegalHistory> {
    let mut tx = snapshot(pool).await?;
    let published = sqlx::query_scalar::<_, bool>(
        "select exists(select 1 from legal_documents where slug=$1 and current_release_id is not null)",
    )
    .bind(slug)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if !published {
        return Err(IdentityError::NotFound);
    }
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "select {SUMMARY}, r.content->'titles'->>$2 as title
         from legal_document_releases r
         where r.slug=$1 and ($3::uuid is null or
             (r.published_at,r.id) < (
                 select c.published_at,c.id from legal_document_releases c where c.slug=$1 and c.id=$3
             ))
         order by r.published_at desc,r.id desc limit $4"
    )))
    .bind(slug)
    .bind(locale.as_str())
    .bind(cursor)
    .bind(PAGE_SIZE + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let mut items = rows
        .iter()
        .map(summary)
        .collect::<IdentityResult<Vec<_>>>()?;
    let next_cursor = if items.len() > PAGE_SIZE as usize {
        items.pop();
        items.last().map(|item| item.release_id)
    } else {
        None
    };
    tx.commit().await.map_err(db_error)?;
    Ok(LegalHistory { items, next_cursor })
}

pub(super) async fn release(
    pool: &PgPool,
    slug: &str,
    id: Uuid,
    locale: LegalLocale,
) -> IdentityResult<LegalRelease> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "select {SUMMARY}, r.content, r.content->'titles'->>$3 as title
         from legal_document_releases r where r.slug=$1 and r.id=$2"
    )))
    .bind(slug)
    .bind(id)
    .bind(locale.as_str())
    .fetch_optional(pool)
    .await
    .map_err(db_error)?
    .ok_or(IdentityError::NotFound)?;
    let Json(content): Json<DraftContent> = row.try_get("content").map_err(db_error)?;
    let sections = content
        .sections
        .into_iter()
        .map(|section| LegalSection {
            id: section.id,
            level: section.level,
            title: section.titles.get(locale).clone(),
            markdown: section.markdown.get(locale).clone(),
        })
        .collect();
    Ok(LegalRelease {
        summary: summary(&row)?,
        locale,
        sections,
    })
}

pub(super) async fn pdf(
    pool: &PgPool,
    slug: &str,
    id: Uuid,
    locale: LegalLocale,
) -> IdentityResult<LegalPdf> {
    let row = sqlx::query(
        "select p.pdf_bytes,p.sha256,r.version from legal_release_pdfs p
         join legal_document_releases r on r.id=p.release_id
         where r.slug=$1 and r.id=$2 and p.locale=$3",
    )
    .bind(slug)
    .bind(id)
    .bind(locale.as_str())
    .fetch_optional(pool)
    .await
    .map_err(db_error)?
    .ok_or(IdentityError::NotFound)?;
    let sha256: Vec<u8> = row.try_get("sha256").map_err(db_error)?;
    Ok(LegalPdf {
        bytes: row.try_get("pdf_bytes").map_err(db_error)?,
        sha256: hex::encode(sha256),
        version: row.try_get("version").map_err(db_error)?,
    })
}

async fn snapshot(pool: &PgPool) -> IdentityResult<Transaction<'_, Postgres>> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query("set transaction isolation level repeatable read, read only")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    Ok(tx)
}

async fn read_revision(tx: &mut Transaction<'_, Postgres>) -> IdentityResult<u64> {
    let revision: i64 =
        sqlx::query_scalar("select revision from legal_catalog_state where singleton")
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    u64::try_from(revision).map_err(|_| IdentityError::Unavailable)
}

fn summary(row: &PgRow) -> IdentityResult<LegalSummary> {
    Ok(LegalSummary {
        slug: row.try_get("slug").map_err(db_error)?,
        category: row.try_get("category").map_err(db_error)?,
        release_id: row.try_get("release_id").map_err(db_error)?,
        version: row.try_get("version").map_err(db_error)?,
        title: row.try_get("title").map_err(db_error)?,
        published_at: row.try_get("published_at").map_err(db_error)?,
        effective_at: row.try_get("effective_at").map_err(db_error)?,
    })
}
