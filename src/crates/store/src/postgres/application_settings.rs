//! Versioned integration settings, encrypted credentials and payment transactions.
mod alipay;
mod payments;
mod wechat;
use super::{
    ProviderCredentialCipher,
    identity::{access, db_error},
    workspace_settings,
};
use crate::JsonObject;
use ovload_admin::{
    model::{
        application_settings::{self, IntegrationDocument},
        identity_access::{
            IdentityError, IdentityManagementActor, IdentityOwner, IdentityResult, IdentitySession,
        },
        workspace_settings::{FeatureSettings, UpdateFeatureSettings, WorkspaceSettingsKind},
    },
    ports::application_settings::ApplicationSettingsStore,
};
use ovload_core::access::Permission;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Row, Transaction};

#[derive(Clone)]
pub struct PgApplicationSettings {
    pub(super) pool: PgPool,
    pub(super) cipher: ProviderCredentialCipher,
}
impl PgApplicationSettings {
    pub fn new(pool: PgPool, cipher: ProviderCredentialCipher) -> Self {
        Self { pool, cipher }
    }
    pub(super) async fn authorize(
        tx: &mut Transaction<'_, Postgres>,
        s: &IdentitySession,
    ) -> IdentityResult<()> {
        let IdentityOwner::Management(principal_id) = s.owner else {
            return Err(IdentityError::Forbidden);
        };
        access::authorize(
            tx,
            IdentityManagementActor {
                principal_id,
                session_id: s.id,
                authority_generation: s.authority_generation,
            },
            Permission::SecuritySettingsManage,
            None,
        )
        .await
    }
    pub(super) fn seal(&self, kind: &str, secrets: &Value) -> IdentityResult<Value> {
        self.cipher
            .seal(
                &format!("application:{kind}"),
                &JsonObject::try_from_value("application credentials", secrets.clone(), 512 * 1024)
                    .map_err(|_| IdentityError::Invalid)?,
            )
            .map_err(|_| IdentityError::Unavailable)
    }
    pub(super) fn open(&self, kind: &str, value: Option<Value>) -> IdentityResult<Value> {
        value
            .map(|v| {
                self.cipher
                    .open(&format!("application:{kind}"), v)
                    .map(|v| v.as_value().clone())
                    .map_err(|_| IdentityError::Unavailable)
            })
            .unwrap_or(Ok(json!({})))
    }
    pub(super) async fn read(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        kind: &str,
        lock: bool,
    ) -> IdentityResult<IntegrationDocument> {
        let defaults = application_settings::defaults(kind)?;
        sqlx::query("insert into application_settings(kind,values) values($1,$2) on conflict(kind) do nothing").bind(kind).bind(defaults).execute(&mut **tx).await.map_err(db_error)?;
        let sql = if lock {
            "select revision,values,credentials from application_settings where kind=$1 for update"
        } else {
            "select revision,values,credentials from application_settings where kind=$1"
        };
        let row = sqlx::query(sql)
            .bind(kind)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
        Ok(IntegrationDocument {
            revision: row.get::<i64, _>("revision") as u64,
            values: row.get("values"),
            secrets: self.open(kind, row.get("credentials"))?,
        })
    }
    pub async fn audit_key(
        pool: &PgPool,
        cipher: &ProviderCredentialCipher,
        node: &str,
    ) -> IdentityResult<Option<String>> {
        let value: Option<Option<Value>> =
            sqlx::query_scalar("select credentials from application_settings where kind='audit'")
                .fetch_optional(pool)
                .await
                .map_err(db_error)?;
        let Some(Some(value)) = value else {
            return Ok(None);
        };
        let secrets = cipher
            .open("application:audit", value)
            .map_err(|_| IdentityError::Unavailable)?;
        Ok(secrets.as_value()[node]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned))
    }
}
#[async_trait::async_trait]
impl ApplicationSettingsStore for PgApplicationSettings {
    async fn feature_settings(
        &self,
        session: &IdentitySession,
        update: Option<(u64, UpdateFeatureSettings)>,
    ) -> IdentityResult<FeatureSettings> {
        let kind = WorkspaceSettingsKind::Features;
        if let Some((_, update)) = &update {
            kind.validate(&update.values)?;
        }
        let IdentityOwner::Management(principal_id) = session.owner else {
            return Err(IdentityError::Forbidden);
        };
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("set local statement_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        Self::authorize(&mut tx, session).await?;
        let mut settings = workspace_settings::load(&mut tx, kind, true).await?;
        let mut audit = self.read(&mut tx, "audit", update.is_some()).await?;
        if let Some((revision, update)) = update {
            if settings.revision != revision || audit.revision != update.credentials_revision {
                return Err(IdentityError::Conflict);
            }
            let nodes = update.values["audit"]["shared"]["endpoints"]
                .as_array()
                .ok_or(IdentityError::Invalid)?;
            let has_node = |id: &str| nodes.iter().any(|node| node["id"].as_str() == Some(id));
            let secrets = audit
                .secrets
                .as_object_mut()
                .ok_or(IdentityError::Unavailable)?;
            let before = secrets.clone();
            secrets.retain(|id, _| has_node(id));
            for (id, secret) in update.audit_secrets {
                match secret {
                    None => {
                        secrets.remove(&id);
                    }
                    Some(value)
                        if !value.is_empty()
                            && value.len() <= 16384
                            && !value.contains('\0')
                            && has_node(&id) =>
                    {
                        secrets.insert(id, Value::String(value));
                    }
                    Some(_) => return Err(IdentityError::Invalid),
                }
            }
            let changed = secrets != &before;
            if changed {
                let changed_keys = before
                    .keys()
                    .chain(secrets.keys())
                    .filter(|key| before.get(*key) != secrets.get(*key))
                    .collect::<std::collections::BTreeSet<_>>();
                let changed_keys = json!(changed_keys);
                let credentials = self.seal("audit", &audit.secrets)?;
                let next: i64 = sqlx::query_scalar(
                    "update application_settings set credentials=$1,revision=revision+1,updated_at=clock_timestamp() where kind='audit' returning revision",
                ).bind(credentials).fetch_one(&mut *tx).await.map_err(db_error)?;
                audit.revision = u64::try_from(next).map_err(|_| IdentityError::Unavailable)?;
                sqlx::query(
                    "insert into identity_audit_events(actor_kind,actor_id,session_id,action,target_kind,metadata) values('management_principal',$1,$2,'application_settings.updated','application_settings',$3)",
                ).bind(principal_id.as_uuid()).bind(session.id.to_string())
                    .bind(json!({"kind":"audit","revision":next,"changedSecrets":changed_keys}))
                    .execute(&mut *tx).await.map_err(db_error)?;
            }
            settings = workspace_settings::update_in(
                &mut tx,
                IdentityManagementActor {
                    principal_id,
                    session_id: session.id,
                    authority_generation: session.authority_generation,
                },
                kind,
                revision,
                update.values,
            )
            .await?;
        }
        let has_audit_secrets = audit
            .secrets
            .as_object()
            .ok_or(IdentityError::Unavailable)?
            .keys()
            .map(|id| (id.clone(), true))
            .collect();
        tx.commit().await.map_err(db_error)?;
        Ok(FeatureSettings {
            settings,
            credentials_revision: audit.revision,
            has_audit_secrets,
        })
    }

    async fn backup_storage(
        &self,
        s: &IdentitySession,
        revision: Option<u64>,
        enabled: Option<bool>,
    ) -> IdentityResult<Value> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        Self::authorize(&mut tx, s).await?;
        let row=sqlx::query("select storage_revision,storage_enabled,last_verified_at is not null verified from backup_settings where id=1 for update").fetch_one(&mut *tx).await.map_err(db_error)?;
        if let Some(enabled) = enabled {
            if revision != Some(row.get::<i64, _>("storage_revision") as u64) {
                return Err(IdentityError::Conflict);
            }
            if enabled && !row.get::<bool, _>("verified") {
                return Err(IdentityError::Invalid);
            }
            let active:bool=sqlx::query_scalar("select exists(select 1 from backup_records where status in('queued','dumping','uploading'))").fetch_one(&mut *tx).await.map_err(db_error)?;
            if active {
                return Err(IdentityError::Conflict);
            }
            sqlx::query("update backup_settings set storage_enabled=$1,storage_revision=storage_revision+1,schedule_enabled=case when $1 then schedule_enabled else false end,next_run_at=case when $1 then next_run_at else null end,updated_at=clock_timestamp() where id=1").bind(enabled).execute(&mut *tx).await.map_err(db_error)?;
            sqlx::query("insert into identity_audit_events(actor_kind,actor_id,session_id,action,target_kind,metadata) values('management_principal',$1,$2,'backup.storage_enabled','backup_settings',$3)").bind(match s.owner{IdentityOwner::Management(id)=>id.as_uuid(),_=>unreachable!()}).bind(s.id.to_string()).bind(json!({"enabled":enabled})).execute(&mut *tx).await.map_err(db_error)?;
        }
        let v:Value=sqlx::query_scalar("select jsonb_build_object('revision',storage_revision,'enabled',storage_enabled) from backup_settings where id=1").fetch_one(&mut *tx).await.map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(v)
    }
    async fn claim_mail(
        &self,
    ) -> IdentityResult<Option<(uuid::Uuid, uuid::Uuid, String, String, Value)>> {
        let lease = uuid::Uuid::now_v7();
        let row=sqlx::query(r#"
            with candidate as (
                select o.id,c.subject,c.body,u.display_name,c.announcement_id,
                    (o.campaign_id is not null and (u.id is null or c.cancelled_at is not null
                    or coalesce(c.expires_at<=now(),false) or not matches_announcement_groups(u.id,u.tenant_id,c.group_ids))) as skip
                from integration_mail_outbox o
                left join mail_campaigns c on c.id=o.campaign_id
                left join mail_subscribers u on u.id=o.user_id and u.email=o.email
                where o.delivered_at is null and not o.skipped and o.next_attempt_at<=now() and o.attempts<12
                order by (o.campaign_id is not null),o.next_attempt_at,o.id for update of o skip locked limit 1
            ), claimed as (
                update integration_mail_outbox o set lease=case when not c.skip then $1::uuid end,
                    skipped=c.skip,attempts=attempts+1,next_attempt_at=now()+interval '60 seconds'
                from candidate c where o.id=c.id returning o.id,o.email,o.purpose,o.skipped,
                    case when o.campaign_id is null then o.variables else jsonb_build_object(
                       'subject',c.subject,'body',c.body,'recipient_name',c.display_name,'announcement',c.announcement_id is not null) end as variables
            ) select * from claimed where not skipped"#).bind(lease).fetch_optional(&self.pool).await.map_err(db_error)?;
        Ok(row.map(|r| {
            (
                r.get("id"),
                lease,
                r.get("email"),
                r.get("purpose"),
                r.get("variables"),
            )
        }))
    }
    async fn finish_mail(
        &self,
        id: uuid::Uuid,
        lease: uuid::Uuid,
        failure: Option<&str>,
    ) -> IdentityResult<()> {
        sqlx::query("update integration_mail_outbox set failure=case when $3 then null else $4 end, delivered_at=case when $3 then clock_timestamp() else null end,lease=null,next_attempt_at=clock_timestamp()+make_interval(secs=>least(3600,30*power(2,least(attempts,7)))::double precision) where id=$1 and lease=$2").bind(id).bind(lease).bind(failure.is_none()).bind(failure).execute(&self.pool).await.map_err(db_error)?;
        Ok(())
    }
    async fn load(
        &self,
        kind: &str,
        current: Option<&IdentitySession>,
    ) -> IdentityResult<IntegrationDocument> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        if let Some(s) = current {
            Self::authorize(&mut tx, s).await?;
        }
        let d = self.read(&mut tx, kind, false).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(d)
    }
    async fn save(
        &self,
        kind: &str,
        s: &IdentitySession,
        revision: u64,
        values: Value,
        input: Value,
    ) -> IdentityResult<IntegrationDocument> {
        application_settings::validate(kind, &values)?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        Self::authorize(&mut tx, s).await?;
        let mut d = self.read(&mut tx, kind, true).await?;
        if revision != d.revision {
            return Err(IdentityError::Conflict);
        }
        for (key, value) in input.as_object().ok_or(IdentityError::Invalid)? {
            let allowed = match kind {
                "mail" => key == "smtpPassword",
                "payment" => [
                    "privateKey",
                    "publicKey",
                    "wechatPrivateKey",
                    "wechatPublicKey",
                    "wechatApiV3Key",
                ]
                .contains(&key.as_str()),
                _ => false,
            };
            if !allowed {
                return Err(IdentityError::Invalid);
            }
            if value.is_null() {
                d.secrets
                    .as_object_mut()
                    .ok_or(IdentityError::Unavailable)?
                    .remove(key);
            } else {
                let value = value
                    .as_str()
                    .filter(|v| v.len() <= 16384 && !v.contains('\0'))
                    .ok_or(IdentityError::Invalid)?;
                if !value.is_empty() {
                    d.secrets[key] = json!(value);
                }
            }
        }
        if kind == "payment" {
            if let Some(key) = d.secrets["privateKey"].as_str() {
                alipay::private_key(key)?;
            }
            if let Some(key) = d.secrets["publicKey"].as_str() {
                alipay::public_key(key)?;
            }
            if let Some(key) = d.secrets["wechatPrivateKey"].as_str() {
                alipay::private_key(key)?;
            }
            if let Some(key) = d.secrets["wechatPublicKey"].as_str() {
                alipay::public_key(key)?;
            }
            if d.secrets["wechatApiV3Key"]
                .as_str()
                .is_some_and(|k| k.len() != 32 || !k.bytes().all(|c| c.is_ascii_graphic()))
            {
                return Err(IdentityError::Invalid);
            }
            let live = values["simulation"] != true;
            if live
                && values["wechatEnabled"] == true
                && wechat::SECRET_NAMES
                    .iter()
                    .any(|name| d.secrets[*name].as_str().is_none())
            {
                return Err(IdentityError::Invalid);
            }
            if live
                && values["enabled"] == true
                && ["privateKey", "publicKey"]
                    .iter()
                    .any(|k| d.secrets[*k].as_str().is_none_or(str::is_empty))
            {
                return Err(IdentityError::Invalid);
            }
        }
        if kind == "payment" {
            for offer in values["userOffers"]
                .as_array()
                .ok_or(IdentityError::Invalid)?
            {
                let exists: bool = sqlx::query_scalar(
                    "select exists(select 1 from identity_users where id::text=$1)",
                )
                .bind(offer["userId"].as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
                if !exists {
                    return Err(IdentityError::Invalid);
                }
            }
        }
        sqlx::query("update application_settings set values=$1,credentials=$2,revision=revision+1,updated_at=clock_timestamp() where kind=$3").bind(&values).bind(self.seal(kind,&d.secrets)?).bind(kind).execute(&mut *tx).await.map_err(db_error)?;
        sqlx::query("insert into identity_audit_events(actor_kind,actor_id,session_id,action,target_kind,metadata) values('management_principal',$1,$2,'application_settings.updated','application_settings',$3)").bind(match s.owner{IdentityOwner::Management(id)=>id.as_uuid(),_=>unreachable!()}).bind(s.id.to_string()).bind(json!({"kind":kind,"revision":revision+1,"changedSecrets":input.as_object().map(|v|v.keys().collect::<Vec<_>>())})).execute(&mut *tx).await.map_err(db_error)?;
        d.values = values;
        d.revision += 1;
        tx.commit().await.map_err(db_error)?;
        Ok(d)
    }
    async fn audit_probe(&self, s: &IdentitySession, id: &str) -> IdentityResult<Value> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        Self::authorize(&mut tx, s).await?;
        let node:Option<Value>=sqlx::query_scalar("select n from workspace_settings w,jsonb_array_elements(w.values->'audit'->'shared'->'endpoints') n where w.kind='features' and n->>'id'=$1").bind(id).fetch_optional(&mut *tx).await.map_err(db_error)?;
        let node = node.ok_or(IdentityError::NotFound)?;
        tx.commit().await.map_err(db_error)?;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_millis(
                node["timeoutMs"]
                    .as_str()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(5000),
            ));
        if let Some(proxy) = node["proxyId"]
            .as_str()
            .filter(|v| !v.is_empty() && *v != "direct")
        {
            let url: String =
                sqlx::query_scalar("select proxy_url from outbound_proxies where id=$1")
                    .bind(proxy)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(db_error)?;
            builder = builder.proxy(reqwest::Proxy::all(&url).map_err(|_| IdentityError::Invalid)?);
        }
        let base = node["baseUrl"]
            .as_str()
            .ok_or(IdentityError::Invalid)?
            .trim_end_matches('/');
        let url = if base.ends_with("/systemone") {
            base.to_owned()
        } else if base.ends_with("/v1") {
            format!("{base}/systemone")
        } else {
            format!("{base}/v1/systemone")
        };
        let mut request=builder.build().map_err(|_|IdentityError::Unavailable)?.post(url).json(&json!({"model":node["model"],"state":"Connection verification","questions":{"connection":{"type":"noul","instructions":"Return true","criteria":{"true":"connection established","false":"connection failed"}}}}));
        if let Some(key) = Self::audit_key(&self.pool, &self.cipher, id).await? {
            request = request.bearer_auth(key)
        }
        let started = std::time::Instant::now();
        let response = request
            .send()
            .await
            .map_err(|_| IdentityError::Unavailable)?;
        if !response.status().is_success() {
            return Err(IdentityError::Unavailable);
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| IdentityError::Unavailable)?
        {
            if bytes.len() + chunk.len() > 262144 {
                return Err(IdentityError::Unavailable);
            }
            bytes.extend(chunk);
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| IdentityError::Unavailable)?;
        if value["answers"]["connection"]["type"] != "noul"
            || value["answers"]["connection"]["noul"]
                .as_f64()
                .is_none_or(|v| !(0.0..=1.0).contains(&v))
        {
            return Err(IdentityError::Unavailable);
        }
        Ok(json!({"ok":true,"latencyMs":started.elapsed().as_millis()}))
    }
    async fn payment_command(
        &self,
        s: &IdentitySession,
        input: Value,
        origin: &str,
        payer_ip: Option<std::net::IpAddr>,
    ) -> IdentityResult<Value> {
        payments::command(self, s, input, origin, payer_ip).await
    }
    async fn wechat_notification(
        &self,
        id: uuid::Uuid,
        message: ovload_admin::model::application_settings::WechatMessage,
    ) -> IdentityResult<()> {
        payments::wechat_notify(self, id, message).await
    }
    async fn payment_notification(&self, input: Vec<(String, String)>) -> IdentityResult<()> {
        payments::notify(self, input).await
    }
}
