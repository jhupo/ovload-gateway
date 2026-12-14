use ovload_admin::{
    model::{
        identity_access::{IdentityError, IdentityOwner, IdentitySession, NewIdentitySession},
        legal::*,
    },
    ports::{
        identity::IdentityStore as _, identity_lifecycle::IdentityLifecycleStore as _,
        legal::LegalStore as _,
    },
};
use ovload_core::engine::authentication::model_key_digest;
use ovload_store::postgres::{PgIdentityLifecycleStore, PgIdentityStore, PgLegalStore};
use uuid::Uuid;

use super::{
    TestDatabase,
    customer_directory::{customer, operator},
};

#[tokio::test]
async fn legal_publications_swap_artifacts_and_consent_together() {
    let Some(db) = TestDatabase::create("legal_pub").await else {
        return;
    };
    let legal = PgLegalStore::new(db.pool.clone());
    let lifecycle = PgIdentityLifecycleStore::new(db.pool.clone());
    let identity = PgIdentityStore::new(db.pool.clone());
    let actor = operator(
        &db.pool,
        None,
        vec!["identity.users.manage", "security.settings.manage"],
    )
    .await;
    let reader = operator(&db.pool, None, vec!["identity.users.read"]).await;
    let owner = customer(&identity, actor, "LegalCustomer").await;
    let slug = "terms";
    let mut catalog = legal.catalog(actor).await.unwrap();
    assert!(matches!(
        legal.catalog(reader).await,
        Err(IdentityError::Forbidden)
    ));
    assert!(matches!(
        lifecycle.consent_policy().await.unwrap(),
        ConsentPolicy::Disabled
    ));

    let mut draft = legal
        .save_draft(actor, slug.into(), 0, content("1.0"))
        .await
        .unwrap();
    assert!(matches!(
        legal
            .save_draft(actor, slug.into(), 0, content("1.0"))
            .await,
        Err(IdentityError::Conflict)
    ));
    let command = PublishLegal {
        drafts: vec![PublishDraft {
            slug: slug.into(),
            revision: draft.revision,
        }],
        required_slugs: vec![slug.into()],
    };
    let publication = legal
        .begin_publication(actor, catalog.revision, "first".into(), command.clone())
        .await
        .unwrap();
    let replay = legal
        .begin_publication(actor, catalog.revision, "first".into(), command)
        .await
        .unwrap();
    assert_eq!(publication.id, replay.id);
    assert!(
        legal
            .directory(LegalLocale::En)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let job = legal.claim().await.unwrap().expect("frozen first release");
    legal.publish(&job, vec![artifact(true)]).await.unwrap();
    assert_eq!(
        legal.publication(actor, job.id).await.unwrap().status,
        "published"
    );
    let ConsentPolicy::Required { set_id, documents } = lifecycle.consent_policy().await.unwrap()
    else {
        panic!("required publication must create a consent set");
    };
    let release = documents[0].release_id;
    assert_eq!(
        legal.directory(LegalLocale::Zh).await.unwrap().items[0].release_id,
        release
    );
    assert_eq!(
        legal.search(LegalLocale::En).await.unwrap().items[0].release_id,
        release
    );
    let pdf = legal.pdf(slug, release, LegalLocale::En).await.unwrap();
    assert!(pdf.bytes.starts_with(b"%PDF-"));
    let summary = legal
        .release(slug, release, LegalLocale::En)
        .await
        .unwrap()
        .summary;
    assert_eq!(summary.effective_at, job.effective_at);
    assert!(summary.published_at >= summary.effective_at);

    catalog = legal.catalog(actor).await.unwrap();
    draft = legal
        .save_draft(actor, slug.into(), 0, content("2.0"))
        .await
        .unwrap();
    let command = PublishLegal {
        drafts: vec![PublishDraft {
            slug: slug.into(),
            revision: draft.revision,
        }],
        required_slugs: vec![slug.into()],
    };
    legal
        .begin_publication(
            actor,
            catalog.revision,
            "invalid-pdf".into(),
            command.clone(),
        )
        .await
        .unwrap();
    let job = legal.claim().await.unwrap().expect("frozen second release");
    assert!(matches!(
        legal.publish(&job, vec![artifact(false)]).await,
        Err(IdentityError::Invalid)
    ));
    legal.fail(&job, "invalid_artifacts").await.unwrap();
    assert_eq!(
        legal
            .history(slug, LegalLocale::En, None)
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let unchanged = lifecycle.consent_policy().await.unwrap();
    let consent = ConsentSubmission {
        set_id,
        locale: LegalLocale::Zh,
    };
    unchanged.require(Some(consent)).unwrap();

    let session = |consent| {
        let id = Uuid::now_v7();
        NewIdentitySession {
            consent,
            session: IdentitySession {
                id: id.into(),
                owner: IdentityOwner::Customer {
                    tenant_id: owner.tenant_id,
                    user_id: owner.id,
                },
                authority_generation: 1,
                expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
            },
            access_digest: model_key_digest(&format!("fixture-legal-access-{id}")),
            csrf_digest: model_key_digest(&format!("fixture-legal-csrf-{id}")),
            previous_session: None,
        }
    };
    assert!(matches!(
        identity.create_session(session(None)).await,
        Err(IdentityError::AgreementChanged)
    ));
    identity
        .create_session(session(Some((consent, ConsentChannel::Password))))
        .await
        .unwrap();

    legal
        .begin_publication(actor, catalog.revision, "retry".into(), command)
        .await
        .unwrap();
    let job = legal
        .claim()
        .await
        .unwrap()
        .expect("requeued second release");
    legal.publish(&job, vec![artifact(true)]).await.unwrap();
    assert!(matches!(
        identity
            .create_session(session(Some((consent, ConsentChannel::OAuth))))
            .await,
        Err(IdentityError::AgreementChanged)
    ));
    assert_eq!(
        legal
            .release(slug, release, LegalLocale::En)
            .await
            .unwrap()
            .summary
            .version,
        "1.0"
    );
    let evidence = legal.acceptances(actor, None).await.unwrap();
    assert_eq!(evidence.items.len(), 1);
    assert_eq!(evidence.items[0].locale.as_deref(), Some("zh"));
    assert_eq!(evidence.items[0].event, "login");
    db.close().await;
}

fn content(version: &str) -> DraftInput {
    DraftInput {
        category: "terms".into(),
        position: 0,
        version: version.into(),
        titles: Localized {
            zh: "条款".into(),
            en: "Terms".into(),
        },
        sections: vec![DraftSection {
            id: "scope".into(),
            level: 2,
            titles: Localized {
                zh: "范围".into(),
                en: "Scope".into(),
            },
            markdown: Localized {
                zh: "条款范围。".into(),
                en: "Terms apply.".into(),
            },
        }],
    }
}

fn artifact(valid: bool) -> LegalArtifact {
    LegalArtifact {
        slug: "terms".into(),
        pdfs: Localized {
            zh: b"%PDF-fixture".to_vec(),
            en: if valid {
                b"%PDF-fixture".to_vec()
            } else {
                Vec::new()
            },
        },
        search: Localized {
            zh: vec!["条款范围。".into()],
            en: vec!["Terms apply.".into()],
        },
    }
}
