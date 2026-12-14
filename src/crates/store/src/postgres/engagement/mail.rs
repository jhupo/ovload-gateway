//! Recipient snapshots and delivery records share the transactional integration outbox.
use super::*;
use chrono::{DateTime, Utc};
use ovload_admin::model::mail_campaign::{MailAudience, MailCommand, MailContent};

struct Campaign {
    id: Uuid,
    content: MailContent,
    audience: MailAudience,
    scheduled: Option<DateTime<Utc>>,
    expires: Option<DateTime<Utc>>,
    announcement: Option<Uuid>,
}

fn targeting(audience: &MailAudience) -> IdentityResult<(Option<&[Uuid]>, &[String])> {
    match audience {
        MailAudience::All => Ok((None, &[])),
        MailAudience::Users { ids } if (1..=1000).contains(&ids.len()) => Ok((Some(ids), &[])),
        MailAudience::Groups { ids } if (1..=256).contains(&ids.len()) => Ok((None, ids)),
        _ => Err(IdentityError::Invalid),
    }
}

const RECIPIENTS: &str = "from mail_subscribers u where ($1::uuid[] is null or u.id=any($1))
    and matches_announcement_groups(u.id,u.tenant_id,$2)";

async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    draft: Campaign,
    expected: i64,
) -> IdentityResult<bool> {
    draft.content.validate()?;
    let (users, groups) = targeting(&draft.audience)?;
    let inserted = sqlx::query("insert into mail_campaigns(id,created_by,announcement_id,subject,body,audience,group_ids,scheduled_at,expires_at)
        values($1,$2,$3,$4,$5,$6,$7,coalesce($8,now()),$9) on conflict do nothing")
        .bind(draft.id).bind(actor).bind(draft.announcement).bind(&draft.content.subject).bind(&draft.content.body)
        .bind(json!(draft.audience)).bind(groups).bind(draft.scheduled).bind(draft.expires)
        .execute(&mut **tx).await.map_err(db_error)?;
    if inserted.rows_affected() == 0 {
        let same: bool = sqlx::query_scalar("select exists(select 1 from mail_campaigns where id=$1 and created_by=$2
          and subject=$3 and body=$4 and audience=$5 and scheduled_at=coalesce($6,created_at) and announcement_id is not distinct from $7)")
          .bind(draft.id).bind(actor).bind(draft.content.subject).bind(draft.content.body).bind(json!(draft.audience))
          .bind(draft.scheduled).bind(draft.announcement).fetch_one(&mut **tx).await.map_err(db_error)?;
        return if same {
            Ok(false)
        } else {
            Err(IdentityError::Conflict)
        };
    }
    if draft.announcement.is_none() && draft.scheduled.is_some_and(|at| at <= Utc::now()) {
        return Err(IdentityError::Invalid);
    }
    let sql=format!("insert into integration_mail_outbox(id,email,purpose,variables,campaign_id,user_id,next_attempt_at)
        select gen_random_uuid(),u.email,'campaign','{{}}',$3,u.id,coalesce($4,now()) {RECIPIENTS}");
    let total = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(users)
        .bind(groups)
        .bind(draft.id)
        .bind(draft.scheduled)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?
        .rows_affected() as i64;
    if expected <= 0 || expected != total {
        return Err(IdentityError::Conflict);
    }
    Ok(true)
}

// Only a not-yet-started snapshot can be replaced. Once delivery starts, this
// announcement keeps its original campaign even across archive/republish cycles.
pub(super) async fn sync_announcement(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    id: Uuid,
    expected: Option<i64>,
) -> IdentityResult<()> {
    let current=sqlx::query("select id,cancelled_at is not null as cancelled from mail_campaigns where announcement_id=$1 for update")
        .bind(id).fetch_optional(&mut **tx).await.map_err(db_error)?;
    let source=sqlx::query("select title,content,group_ids,starts_at,ends_at from announcements where id=$1 and sync_mail and status='published' and (ends_at is null or ends_at>now())")
        .bind(id).fetch_optional(&mut **tx).await.map_err(db_error)?;
    if let Some(row) = current {
        let campaign: Uuid = row.get("id");
        if row.get::<bool, _>("cancelled") {
            return Ok(());
        }
        sqlx::query("select id from integration_mail_outbox where campaign_id=$1 for update")
            .bind(campaign)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        let started:bool=sqlx::query_scalar("select exists(select 1 from integration_mail_outbox where campaign_id=$1 and attempts>0)").bind(campaign).fetch_one(&mut **tx).await.map_err(db_error)?;
        if started {
            if source.is_none() {
                cancel(tx, campaign).await?;
            }
            return Ok(());
        }
        sqlx::query("delete from integration_mail_outbox where campaign_id=$1")
            .bind(campaign)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
        sqlx::query("delete from mail_campaigns where id=$1")
            .bind(campaign)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    if let Some(row) = source {
        let ids: Vec<String> = row.get("group_ids");
        let audience = if ids.is_empty() {
            MailAudience::All
        } else {
            MailAudience::Groups { ids }
        };
        enqueue(
            tx,
            actor,
            Campaign {
                id: Uuid::now_v7(),
                content: MailContent {
                    subject: row.get("title"),
                    body: row.get("content"),
                },
                audience,
                scheduled: row.get("starts_at"),
                expires: row.get("ends_at"),
                announcement: Some(id),
            },
            expected.ok_or(IdentityError::Invalid)?,
        )
        .await?;
    }
    Ok(())
}

async fn cancel(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> IdentityResult<()> {
    sqlx::query(
        "update mail_campaigns set cancelled_at=now() where id=$1 and cancelled_at is null",
    )
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    sqlx::query("update integration_mail_outbox set skipped=true,failure='cancelled' where campaign_id=$1 and delivered_at is null and attempts<12 and (lease is null or next_attempt_at<=now())").bind(id).execute(&mut **tx).await.map_err(db_error)?;
    Ok(())
}

pub(super) async fn execute(
    tx: &mut Transaction<'_, Postgres>,
    session: &IdentitySession,
    command: MailCommand,
) -> IdentityResult<Value> {
    let actor = management(tx, session, Permission::SecuritySettingsManage).await?;
    management(tx, session, Permission::IdentityUsersRead).await?;
    let (id, action) = match command {
        MailCommand::Search { query } => {
            if query.len() > 320 {
                return Err(IdentityError::Invalid);
            }
            return sqlx::query_scalar("select coalesce(jsonb_agg(s),'[]') from (select id,display_name as name,email from mail_subscribers
              where strpos(lower(display_name),lower($1))>0 or strpos(lower(email),lower($1))>0 or id::text=lower($1)
              order by display_name,id limit 30) s").bind(query.trim()).fetch_one(&mut **tx).await.map_err(db_error);
        }
        MailCommand::Count { audience } => {
            let (users, groups) = targeting(&audience)?;
            let count: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select count(*) {RECIPIENTS}")))
                    .bind(users)
                    .bind(groups)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(db_error)?;
            return Ok(json!({"total":count}));
        }
        MailCommand::List {
            search,
            statuses,
            offset,
            limit,
        } => {
            if search.len() > 640 || statuses.len() > 5 || offset < 0 || !(1..=100).contains(&limit)
            {
                return Err(IdentityError::Invalid);
            }
            return sqlx::query_scalar("with filtered as (select * from mail_campaign_status where strpos(lower(subject),lower($1))>0 and (cardinality($2::text[])=0 or status=any($2)))
             select jsonb_build_object('total',(select count(*) from filtered),'items',coalesce(jsonb_agg(s),'[]')) from (select * from filtered order by created_at desc,id desc limit $3 offset $4) s")
             .bind(search.trim()).bind(statuses).bind(limit).bind(offset).fetch_one(&mut **tx).await.map_err(db_error);
        }
        MailCommand::Detail {
            id,
            offset,
            limit,
            failed_only,
        } => {
            if offset < 0 || !(1..=100).contains(&limit) {
                return Err(IdentityError::Invalid);
            }
            return sqlx::query_scalar("with recipients as (select * from mail_delivery_status where campaign_id=$1 and (not $4 or status='failed'))
             select jsonb_build_object('subject',subject,'body',body,'audience',audience,'total',(select count(*) from recipients),'items',
             (select coalesce(jsonb_agg(s),'[]') from (select id,email,status,attempts,failure,delivered_at from recipients order by id limit $2 offset $3) s)) from mail_campaigns where id=$1")
             .bind(id).bind(limit).bind(offset).bind(failed_only).fetch_optional(&mut **tx).await.map_err(db_error)?.ok_or(IdentityError::NotFound);
        }
        MailCommand::Create {
            id,
            content,
            audience,
            expected,
            scheduled,
        } => {
            if !enqueue(
                tx,
                actor,
                Campaign {
                    id,
                    content,
                    audience,
                    scheduled,
                    expires: None,
                    announcement: None,
                },
                expected,
            )
            .await?
            {
                return Ok(json!({"id":id}));
            }
            (id, "mail.created")
        }
        MailCommand::Retry { id } => {
            lock_campaign(tx, id).await?;
            let result=sqlx::query("update integration_mail_outbox set attempts=0,lease=null,failure=null,next_attempt_at=now()
              where campaign_id=$1 and delivered_at is null and attempts>=12 and not skipped and (lease is null or next_attempt_at<=now())")
              .bind(id).execute(&mut **tx).await.map_err(db_error)?;
            if result.rows_affected() == 0 {
                return Err(IdentityError::Conflict);
            }
            (id, "mail.retried")
        }
        MailCommand::Cancel { id } => {
            lock_campaign(tx, id).await?;
            cancel(tx, id).await?;
            (id, "mail.cancelled")
        }
    };
    sqlx::query("insert into identity_audit_events(actor_kind,actor_id,session_id,action,target_kind,target_id,metadata) values('management_principal',$1,$2,$3,'mail_campaign',$4,'{}')")
        .bind(actor).bind(session.id.to_string()).bind(action).bind(id).execute(&mut **tx).await.map_err(db_error)?;
    Ok(json!({"id":id}))
}
async fn lock_campaign(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> IdentityResult<()> {
    sqlx::query("select id from mail_campaigns where id=$1 and cancelled_at is null and (expires_at is null or expires_at>now()) for update")
        .bind(id).fetch_optional(&mut **tx).await.map_err(db_error)?.ok_or(IdentityError::Conflict)?;
    Ok(())
}
