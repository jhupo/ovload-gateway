use crate::{
    model::identity_access::{IdentityError, IdentityResult, IdentitySession},
    ports::{
        application_settings::ApplicationSettingsStore,
        identity_notification::IdentityNotificationSender,
    },
};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct ApplicationSettingsService {
    store: Arc<dyn ApplicationSettingsStore>,
    mail: Option<Arc<dyn IdentityNotificationSender>>,
}
impl ApplicationSettingsService {
    pub async fn backup_storage(
        &self,
        s: &IdentitySession,
        revision: Option<u64>,
        enabled: Option<bool>,
    ) -> IdentityResult<Value> {
        self.store.backup_storage(s, revision, enabled).await
    }
    pub async fn mail_ready(&self) -> bool {
        match &self.mail {
            Some(sender) => sender.available().await,
            None => false,
        }
    }
    pub async fn deliver_mail(&self) -> IdentityResult<()> {
        let Some(mail) = &self.mail else {
            return Ok(());
        };
        if !mail.available().await {
            return Ok(());
        }
        // At most four deliveries per two-second worker cycle. System mail sorts first.
        let mut deliveries = futures::stream::FuturesUnordered::new();
        for _ in 0..4 {
            deliveries.push(self.deliver_one(mail.as_ref()));
        }
        use futures::StreamExt as _;
        let mut result = Ok(());
        while let Some(delivery) = deliveries.next().await {
            result = result.and(delivery);
        }
        result
    }
    async fn deliver_one(&self, mail: &dyn IdentityNotificationSender) -> IdentityResult<()> {
        let Some((id, lease, email, purpose, variables)) = self.store.claim_mail().await? else {
            return Ok(());
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            mail.send(crate::ports::identity_notification::IdentityNotification {
                email,
                purpose,
                variables,
                token: secrecy::SecretString::from(String::new()),
            }),
        )
        .await
        .map_err(|_| IdentityError::Unavailable)
        .and_then(|r| r);
        let failure = match &result {
            Ok(()) => None,
            Err(IdentityError::Invalid) => Some("invalid"),
            Err(_) => Some("transport"),
        };
        self.store.finish_mail(id, lease, failure).await?;
        result
    }
    pub fn new(
        store: Arc<dyn ApplicationSettingsStore>,
        mail: Option<Arc<dyn IdentityNotificationSender>>,
    ) -> Self {
        Self { store, mail }
    }
    pub async fn load(&self, kind: &str, s: &IdentitySession) -> IdentityResult<Value> {
        Ok(self.store.load(kind, Some(s)).await?.public())
    }
    pub async fn save(
        &self,
        kind: &str,
        s: &IdentitySession,
        revision: u64,
        values: Value,
        secrets: Value,
    ) -> IdentityResult<Value> {
        crate::model::application_settings::validate(kind, &values)?;
        Ok(self
            .store
            .save(kind, s, revision, values, secrets)
            .await?
            .public())
    }
    pub async fn feature_settings(
        &self,
        session: &IdentitySession,
        update: Option<(u64, crate::model::workspace_settings::UpdateFeatureSettings)>,
    ) -> IdentityResult<crate::model::workspace_settings::FeatureSettings> {
        self.store.feature_settings(session, update).await
    }
    pub async fn test_mail(
        &self,
        s: &IdentitySession,
        recipient: Option<String>,
        content: Option<crate::model::mail_campaign::MailContent>,
    ) -> IdentityResult<Value> {
        self.store.load("mail", Some(s)).await?;
        let mail = self.mail.as_ref().ok_or(IdentityError::Unavailable)?;
        if let Some(content) = content {
            content.validate()?;
            let email = recipient.ok_or(IdentityError::Invalid)?;
            let variables = json!({
                "subject":content.subject,
                "body":content.body,
                "recipient_name":"Demo user",
            });
            mail.send(crate::ports::identity_notification::IdentityNotification {
                email,
                purpose: "campaign".into(),
                token: secrecy::SecretString::from(String::new()),
                variables,
            })
            .await?;
        } else {
            mail.test(recipient).await?;
        }
        Ok(json!({"ok":true}))
    }
    pub async fn audit_probe(&self, s: &IdentitySession, id: &str) -> IdentityResult<Value> {
        self.store.audit_probe(s, id).await
    }
    pub async fn payment(
        &self,
        s: &IdentitySession,
        input: Value,
        origin: &str,
        payer_ip: Option<std::net::IpAddr>,
    ) -> IdentityResult<Value> {
        self.store.payment_command(s, input, origin, payer_ip).await
    }
    pub async fn wechat_notify(
        &self,
        id: uuid::Uuid,
        message: crate::model::application_settings::WechatMessage,
    ) -> IdentityResult<()> {
        self.store.wechat_notification(id, message).await
    }
    pub async fn notify(&self, input: Vec<(String, String)>) -> IdentityResult<()> {
        self.store.payment_notification(input).await
    }
}
