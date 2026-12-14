use chrono::{DateTime, Utc};
use ovload_admin::model::{
    engagement::{
        ReferralCursor, ReferralHistoryItems, ReferralHistoryKind, ReferralHistoryPage,
        ReferralHistoryQuery, ReferralInvitation, ReferralRebate, ReferralRebateStatus,
        ReferralSummary, ReferralTransfer,
    },
    identity_access::{IdentityError, IdentityResult, IdentitySession},
    workspace_settings::WorkspaceSettingsKind,
};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::{access, begin, customer, db_error, workspace_settings};

pub(in crate::postgres) async fn summary(
    pool: &PgPool,
    session: &IdentitySession,
) -> IdentityResult<ReferralSummary> {
    let (_, user) = customer(session)?;
    let mut tx = begin(pool).await?;
    access::lock_session(&mut tx, session).await?;
    let settings = workspace_settings::load(&mut tx, WorkspaceSettingsKind::Features, false)
        .await?
        .values["referral"]
        .clone();
    let (code, invited, total, available, frozen) = balances(&mut tx, user).await?;
    let result = ReferralSummary {
        enabled: settings["enabled"] == true,
        rate: rate(&settings, Some(user)).to_owned(),
        freeze_hours: settings["freezeHours"].as_str().unwrap_or("0").to_owned(),
        code,
        available,
        frozen,
        total,
        invited,
    };
    tx.commit().await.map_err(db_error)?;
    Ok(result)
}

pub(super) fn rate(settings: &serde_json::Value, user: Option<Uuid>) -> &str {
    let override_rate = user.and_then(|user| {
        let user = user.to_string();
        settings["overrides"]
            .as_array()?
            .iter()
            .find(|row| row["userId"].as_str() == Some(user.as_str()))?["rate"]
            .as_str()
            .filter(|rate| !rate.is_empty())
    });
    override_rate
        .or_else(|| settings["rate"].as_str())
        .unwrap_or("0")
}

pub(super) async fn balances(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> IdentityResult<(String, i64, String, String, String)> {
    sqlx::query_as(
        "select a.code, (select count(*) from referral_invitations where inviter_id = a.user_id),
                b.total::text, (b.total - b.frozen - t.transferred)::text, b.frozen::text
         from referral_accounts a
         cross join lateral (
             select coalesce(sum(amount_usd), 0) as total,
                    coalesce(sum(amount_usd) filter (where available_at > statement_timestamp()), 0) as frozen
             from referral_rebates where inviter_id = a.user_id
         ) b
         cross join lateral (
             select coalesce(sum(amount_usd), 0) as transferred
             from referral_transfers where user_id = a.user_id
         ) t
         where a.user_id = $1",
    )
    .bind(user)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)
}

pub(in crate::postgres) async fn history(
    pool: &PgPool,
    session: &IdentitySession,
    query: ReferralHistoryQuery,
) -> IdentityResult<ReferralHistoryPage> {
    let (_, user) = customer(session)?;
    if !(1..=100).contains(&query.limit)
        || query.search.chars().count() > 100
        || (query.status.is_some() && !matches!(query.kind, ReferralHistoryKind::Rebates))
    {
        return Err(IdentityError::Invalid);
    }
    let (before, before_id) = query.before.map_or((None, None), |cursor| {
        (Some(cursor.created_at), Some(cursor.id))
    });
    let limit = i64::from(query.limit) + 1;
    let search = query.search.trim();
    let mut tx = begin(pool).await?;
    access::lock_session(&mut tx, session).await?;
    let page = match query.kind {
        ReferralHistoryKind::Invitations => {
            let rows = sqlx::query_as::<_, (Uuid, DateTime<Utc>, String)>(
                "select i.invitee_id, i.created_at, u.display_name
                 from referral_invitations i join identity_users u on u.id = i.invitee_id
                 where i.inviter_id = $1
                   and ($2::timestamptz is null or (i.created_at, i.invitee_id) < ($2, $3))
                   and ($5 = '' or strpos(lower(u.display_name), lower($5)) > 0
                                or strpos(i.invitee_id::text, lower($5)) > 0)
                 order by i.created_at desc, i.invitee_id desc limit $4",
            )
            .bind(user)
            .bind(before)
            .bind(before_id)
            .bind(limit)
            .bind(search)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
            finish_page(
                rows,
                query.limit,
                ReferralHistoryItems::Invitations,
                |(id, registered_at, invitee)| {
                    (
                        ReferralCursor {
                            created_at: registered_at,
                            id,
                        },
                        ReferralInvitation {
                            id,
                            invitee,
                            registered_at,
                        },
                    )
                },
            )
        }
        ReferralHistoryKind::Rebates => {
            let frozen = query
                .status
                .map(|status| matches!(status, ReferralRebateStatus::Frozen));
            let rows = sqlx::query_as::<_, (Uuid, DateTime<Utc>, String, i64, i64, bool)>(
                "select r.id, r.created_at, u.display_name, round(c.amount_usd * 100)::bigint,
                        round(r.amount_usd * 100)::bigint, r.available_at > statement_timestamp()
                 from referral_rebates r
                 join identity_users u on u.id = r.invitee_id
                 join confirmed_recharges c on c.id = r.recharge_id
                 where r.inviter_id = $1
                   and ($2::timestamptz is null or (r.created_at, r.id) < ($2, $3))
                   and ($5 = '' or strpos(lower(u.display_name), lower($5)) > 0
                                or strpos(r.id::text, lower($5)) > 0)
                   and ($6::boolean is null or (r.available_at > statement_timestamp()) = $6)
                 order by r.created_at desc, r.id desc limit $4",
            )
            .bind(user)
            .bind(before)
            .bind(before_id)
            .bind(limit)
            .bind(search)
            .bind(frozen)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
            finish_page(
                rows,
                query.limit,
                ReferralHistoryItems::Rebates,
                |(id, created_at, invitee, purchase_cents, rebate_cents, frozen)| {
                    let status = if frozen {
                        ReferralRebateStatus::Frozen
                    } else {
                        ReferralRebateStatus::Released
                    };
                    (
                        ReferralCursor { created_at, id },
                        ReferralRebate {
                            id,
                            invitee,
                            purchase_cents,
                            rebate_cents,
                            status,
                            created_at,
                        },
                    )
                },
            )
        }
        ReferralHistoryKind::Transfers => {
            let rows = sqlx::query_as::<_, (Uuid, DateTime<Utc>, i64)>(
                "select r.id, r.created_at, round(r.amount_usd * 100)::bigint
                 from referral_transfers r
                 where r.user_id = $1
                   and ($2::timestamptz is null or (r.created_at, r.id) < ($2, $3))
                   and ($5 = '' or strpos(r.id::text, lower($5)) > 0)
                 order by r.created_at desc, r.id desc limit $4",
            )
            .bind(user)
            .bind(before)
            .bind(before_id)
            .bind(limit)
            .bind(search)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
            finish_page(
                rows,
                query.limit,
                ReferralHistoryItems::Transfers,
                |(id, created_at, amount_cents)| {
                    (
                        ReferralCursor { created_at, id },
                        ReferralTransfer {
                            id,
                            amount_cents,
                            created_at,
                        },
                    )
                },
            )
        }
    };
    tx.commit().await.map_err(db_error)?;
    Ok(page)
}

fn finish_page<T, R>(
    mut rows: Vec<T>,
    limit: u16,
    wrap: impl FnOnce(Vec<R>) -> ReferralHistoryItems,
    map: impl Fn(T) -> (ReferralCursor, R),
) -> ReferralHistoryPage {
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let mut next_cursor = None;
    let items = rows
        .into_iter()
        .map(|row| {
            let (cursor, item) = map(row);
            if has_more {
                next_cursor = Some(cursor);
            }
            item
        })
        .collect();
    ReferralHistoryPage {
        records: wrap(items),
        next_cursor,
    }
}
