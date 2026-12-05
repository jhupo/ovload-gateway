use super::*;

use futures::StreamExt as _;
use serde_json::{Value, json};

fn docker_config(fixture: &Fixture, api_base: &str) -> SystemUpdateConfig {
    let mut config = fixture.config(api_base);
    config.deployment_mode = "docker".to_owned();
    config.docker_updater_enabled = true;
    config.update_repository = Some("Jhupo/Ovload-Gateway".to_owned());
    fs::create_dir(&config.docker_updater_dir).unwrap();
    config
}

fn command(config: &SystemUpdateConfig) -> Value {
    serde_json::from_slice(&fs::read(config.docker_updater_dir.join("command.json")).unwrap())
        .unwrap()
}

fn report(config: &SystemUpdateConfig, command: &Value, step: &str) {
    let operation = json!({
        "operationId": command["operationId"],
        "action": command["action"],
        "targetVersion": command["targetVersion"],
        "requestedAt": command["requestedAt"],
        "events": [
            {"step":"queued","message":"queued","at":command["requestedAt"]},
            {"step":step,"message":step,"at":command["requestedAt"]},
        ],
    });
    fs::write(
        config.docker_updater_dir.join("status.json"),
        json!({
            "previousVersion":"1.0.0",
            "operation": operation,
        })
        .to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn docker_update_queues_only_the_canonical_ghcr_image_and_replays_progress() {
    let fixture = Fixture::new();
    let server = MockServer::start().await;
    let config = docker_config(&fixture, &format!("{}/repos", server.uri()));
    Mock::given(method("GET"))
        .and(path("/repos/Jhupo/Ovload-Gateway/releases"))
        .respond_with(release_response(TARGET_VERSION, Vec::new()))
        .mount(&server)
        .await;
    let service = ProcessSystemOperations::new(CancellationToken::new(), config.clone());
    let detail = service.update_detail(true, None).await.unwrap();
    assert!(detail.update_supported && detail.has_update);
    let accepted = service
        .perform_test_update(Some(TARGET_VERSION.to_owned()))
        .await
        .unwrap();
    assert_eq!(accepted.kind(), SystemOperationKind::Update);
    let request = command(&config);
    assert_eq!(request["action"], "update");
    assert_eq!(request["targetVersion"], TARGET_VERSION);
    assert_eq!(
        request["image"],
        format!("ghcr.io/jhupo/ovload-gateway:v{TARGET_VERSION}")
    );
    assert_eq!(
        service.update_status().await.unwrap().operation.status,
        SystemOperationStatus::Running
    );
    assert!(
        service
            .restart(Arc::new(AllowingUpdatePreflight))
            .await
            .is_err()
    );

    report(&config, &request, "rolled_back");
    fs::remove_file(config.docker_updater_dir.join("command.json")).unwrap();
    let replacement = ProcessSystemOperations::new(CancellationToken::new(), config);
    let mut events = replacement.update_events();
    assert_eq!(events.next().await.unwrap().step.as_deref(), Some("queued"));
    let terminal = events.next().await.unwrap();
    assert_eq!(terminal.step.as_deref(), Some("rolled_back"));
    assert!(terminal.terminal);
    let status = replacement.update_status().await.unwrap();
    assert_eq!(status.operation.status, SystemOperationStatus::Failed);
    assert_eq!(status.previous_version.as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn docker_update_rejects_unsafe_versions_and_disabled_helper() {
    let fixture = Fixture::new();
    let mut config = docker_config(&fixture, "http://127.0.0.1:1/repos");
    let service = ProcessSystemOperations::new(CancellationToken::new(), config.clone());
    for target in [
        "vv1.2.3",
        "1.2.3+build",
        "1.2.3;id",
        "ghcr.io/other/app:v1.2.3",
    ] {
        let error = service
            .perform_test_update(Some(target.to_owned()))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), SystemOperationErrorKind::Invalid, "{target}");
    }
    assert!(!config.docker_updater_dir.join("command.json").exists());

    config.docker_updater_enabled = false;
    let disabled = ProcessSystemOperations::new(CancellationToken::new(), config);
    let detail = disabled.update_detail(false, None).await.unwrap();
    assert!(!detail.update_supported);
    assert!(
        detail
            .unsupported_reason
            .unwrap()
            .contains("CPR_DOCKER_UPDATER_ENABLED")
    );
}

#[tokio::test]
async fn docker_rollback_and_restart_dispatch_without_an_image_argument() {
    let fixture = Fixture::new();
    let config = docker_config(&fixture, "http://127.0.0.1:1/repos");
    let cancellation = CancellationToken::new();
    let service = ProcessSystemOperations::new(cancellation.clone(), config.clone());
    assert!(
        service
            .rollback(Arc::new(AllowingUpdatePreflight))
            .await
            .is_err()
    );
    fs::write(
        config.docker_updater_dir.join("status.json"),
        r#"{"previousVersion":"1.0.0","operation":null}"#,
    )
    .unwrap();
    for action in ["rollback", "restart"] {
        let accepted = if action == "rollback" {
            service.rollback(Arc::new(AllowingUpdatePreflight)).await
        } else {
            service.restart(Arc::new(AllowingUpdatePreflight)).await
        }
        .unwrap();
        let request = command(&config);
        assert_eq!(request["action"], action);
        assert!(request.get("image").is_none());
        assert_eq!(
            accepted.kind(),
            if action == "rollback" {
                SystemOperationKind::Rollback
            } else {
                SystemOperationKind::Restart
            }
        );
        report(&config, &request, "completed");
        fs::remove_file(config.docker_updater_dir.join("command.json")).unwrap();
        assert_eq!(
            service.update_status().await.unwrap().operation.status,
            SystemOperationStatus::Succeeded
        );
    }
    assert!(!cancellation.is_cancelled());
}
