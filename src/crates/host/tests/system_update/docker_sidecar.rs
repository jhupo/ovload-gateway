use std::{
    collections::VecDeque,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use chrono::Utc;
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, UnixListener},
    task::JoinHandle,
};

use super::{
    engine::Engine,
    state::{SavedImage, State, Transaction},
    worker::{Worker, health_client},
};
use crate::system_update::docker::{Action, Operation, Step};

const REPO: &str = "ghcr.io/jhupo/ovload-gateway";
const ORIGINAL: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TARGET: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NAME: &str = "custom-gateway-1";

struct Call {
    method: Method,
    path: &'static str,
    query: Vec<(&'static str, String)>,
    body: Option<Value>,
    status: StatusCode,
    response: Bytes,
    healthy: Option<bool>,
}

impl Call {
    fn new(method: Method, path: &'static str, response: Value) -> Self {
        Self {
            method,
            path,
            query: Vec::new(),
            body: None,
            status: StatusCode::OK,
            response: Bytes::from(response.to_string()),
            healthy: None,
        }
    }

    fn query(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.query.push((key, value.into()));
        self
    }

    fn healthy(mut self, healthy: bool) -> Self {
        self.healthy = Some(healthy);
        self
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    worker: Worker,
    calls: Arc<Mutex<VecDeque<Call>>>,
    engine: JoinHandle<()>,
    health: JoinHandle<()>,
}

impl Fixture {
    async fn new(calls: Vec<Call>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("engine.sock");
        let engine = UnixListener::bind(&socket).unwrap();
        let health = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let health_url = format!("http://{}/healthz", health.local_addr().unwrap());
        let healthy = Arc::new(AtomicBool::new(false));
        let trace = Arc::new(Mutex::new(VecDeque::from(calls)));
        let engine_task = tokio::spawn(serve_engine(engine, trace.clone(), healthy.clone()));
        let health_task = tokio::spawn(serve_health(health, healthy));
        let path = dir.path().join("runtime/updater");
        let owner = dir.path().metadata().unwrap();
        let state = State::open(path.clone(), owner.uid(), owner.gid(), owner.uid()).unwrap();
        state.initialize_status().unwrap();
        let worker = Worker {
            engine: Engine {
                socket,
                project: "custom".to_owned(),
                service: "gateway".to_owned(),
            },
            state,
            repository: REPO.to_owned(),
            health_url,
            health_timeout: Duration::from_millis(120),
            client: health_client().unwrap(),
        };
        Self {
            _dir: dir,
            path,
            worker,
            calls: trace,
            engine: engine_task,
            health: health_task,
        }
    }

    fn command(&self, action: &str, image: Option<&str>) {
        let mut command = json!({
            "operationId": format!("sysop-{action}-1234-1"), "action": action, "requestedAt": Utc::now()
        });
        if let Some(image) = image {
            command["targetVersion"] = json!("1.2.3");
            command["image"] = json!(image);
        }
        fs::write(self.path.join("command.json"), command.to_string()).unwrap();
    }

    fn result(&self, step: &str) -> Value {
        assert!(
            self.calls.lock().unwrap().is_empty(),
            "missing Engine calls"
        );
        assert!(!self.path.join("command.json").exists());
        assert!(!self.path.join(".sidecar/transaction.json").exists());
        let status: Value =
            serde_json::from_slice(&fs::read(self.path.join("status.json")).unwrap()).unwrap();
        assert_eq!(
            status["operation"]["events"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["step"],
            step
        );
        status
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.engine.abort();
        self.health.abort();
    }
}

async fn serve_engine(
    listener: UnixListener,
    calls: Arc<Mutex<VecDeque<Call>>>,
    healthy: Arc<AtomicBool>,
) {
    while let Ok((socket, _)) = listener.accept().await {
        let calls = calls.clone();
        let healthy = healthy.clone();
        let service = service_fn(move |request: Request<Incoming>| {
            let calls = calls.clone();
            let healthy = healthy.clone();
            async move {
                let (parts, body) = request.into_parts();
                let expected = calls
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected Engine call");
                let path = percent_encoding::percent_decode_str(parts.uri.path())
                    .decode_utf8()
                    .unwrap();
                assert_eq!(path, format!("/v1.44{}", expected.path));
                assert_eq!(parts.method, expected.method);
                let url = reqwest::Url::parse(&format!("http://docker{}", parts.uri)).unwrap();
                for (key, expected) in expected.query {
                    assert!(
                        url.query_pairs()
                            .any(|(name, value)| name == key && value == expected),
                        "missing {key} in {url}"
                    );
                }
                if let Some(expected) = expected.body {
                    let actual: Value =
                        serde_json::from_slice(&body.collect().await.unwrap().to_bytes()).unwrap();
                    assert_eq!(actual, expected);
                }
                if let Some(value) = expected.healthy {
                    healthy.store(value, Ordering::SeqCst);
                }
                Ok::<_, std::convert::Infallible>(
                    Response::builder()
                        .status(expected.status)
                        .body(Full::new(expected.response))
                        .unwrap(),
                )
            }
        });
        tokio::spawn(async move {
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(socket), service)
                .await;
        });
    }
}

async fn serve_health(listener: TcpListener, healthy: Arc<AtomicBool>) {
    while let Ok((socket, _)) = listener.accept().await {
        let healthy = healthy.clone();
        let service = service_fn(move |request: Request<Incoming>| {
            assert_eq!(request.uri().path(), "/healthz");
            let status = if healthy.load(Ordering::SeqCst) {
                204
            } else {
                503
            };
            async move {
                Ok::<_, std::convert::Infallible>(
                    Response::builder()
                        .status(status)
                        .body(Full::new(Bytes::new()))
                        .unwrap(),
                )
            }
        });
        tokio::spawn(async move {
            let _ = http1::Builder::new()
                .serve_connection(TokioIo::new(socket), service)
                .await;
        });
    }
}

fn config(operation: Option<&str>) -> Value {
    let mut config = json!({
        "Image": "ovload-gateway:local", "Env": ["KEY=value"], "Cmd": ["serve"], "User": "10001:10001",
        "Labels": {"com.docker.compose.project": "custom", "com.docker.compose.service": "gateway"}
    });
    if let Some(operation) = operation {
        config["Labels"]["io.ovload.update.operation"] = json!(operation);
    }
    config
}

fn host_config() -> Value {
    json!({"NetworkMode":"custom_edge","ReadonlyRootfs":true,"CapDrop":["ALL"]})
}

fn endpoint(name: &str) -> Value {
    json!({"Aliases": ["gateway", name], "Links": null, "IPAMConfig": null})
}

fn container(id: &str, name: &str, image: &str, running: bool, operation: Option<&str>) -> Value {
    let mut edge = endpoint("edge");
    edge["EndpointID"] = json!("discarded");
    edge["NetworkID"] = json!("discarded");
    edge["IPAddress"] = json!("172.20.0.2");
    let mut data = endpoint("data");
    data["MacAddress"] = json!("discarded");
    data["Gateway"] = json!("discarded");
    json!({
        "Name": format!("/{name}"), "Id": id, "Image": image, "Config": config(operation),
        "HostConfig": host_config(), "State": {"Running":running},
        "NetworkSettings": {"Networks":{"custom_edge":edge,"custom_data":data}}
    })
}

fn gateway() -> Vec<Call> {
    vec![
        Call::new(Method::GET, "/containers/json", json!([{"Id":"old"}])).query("filters",
            r#"{"label":["com.docker.compose.project=custom","com.docker.compose.service=gateway"],"status":["running"]}"#),
        Call::new(Method::GET, "/containers/old/json", container("old", NAME, ORIGINAL, true, None)),
    ]
}

fn image(id: &str, version: &str) -> Value {
    json!({"Id":id,"Config":{"Labels":{"org.opencontainers.image.version":version}}})
}

fn pull() -> Call {
    let mut call = Call::new(Method::POST, "/images/create", Value::Null)
        .query("fromImage", REPO)
        .query("tag", "v1.2.3");
    call.response = Bytes::from_static(b"{\"status\":\"Pulling\"}\n{\"status\":\"Done\"}\n");
    call
}

fn pin() -> Vec<Call> {
    vec![
        Call::new(
            Method::GET,
            "/images/sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/json",
            image(ORIGINAL, "1.0.0"),
        ),
        Call::new(
            Method::POST,
            "/images/sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/tag",
            Value::Null,
        )
        .query("repo", "ovload-gateway-rollback")
        .query("tag", &ORIGINAL[7..]),
    ]
}

fn replace(action: &str, target: &str, healthy: bool) -> Vec<Call> {
    let operation = format!("sysop-{action}-1234-1");
    let mut payload = config(Some(&operation));
    payload["Image"] = json!(target);
    payload["HostConfig"] = host_config();
    payload["NetworkingConfig"] = json!({"EndpointsConfig": {"custom_edge":endpoint("edge")}});
    let mut create =
        Call::new(Method::POST, "/containers/create", json!({"Id":"new"})).query("name", NAME);
    create.body = Some(payload);
    let mut connect = Call::new(Method::POST, "/networks/custom_data/connect", Value::Null);
    connect.body = Some(json!({"Container":"new","EndpointConfig":endpoint("data")}));
    vec![
        Call::new(Method::POST, "/containers/old/stop", Value::Null).query("t", "60"),
        Call::new(Method::POST, "/containers/old/rename", Value::Null)
            .query("name", format!("{NAME}-rollback")),
        create,
        connect,
        Call::new(
            Method::GET,
            "/containers/new/json",
            container("new", NAME, TARGET, false, Some(&operation)),
        ),
        Call::new(Method::POST, "/containers/new/start", Value::Null).healthy(healthy),
    ]
}

fn restore(action: &str) -> Vec<Call> {
    let operation = format!("sysop-{action}-1234-1");
    vec![
        Call::new(
            Method::GET,
            "/containers/custom-gateway-1/json",
            container("new", NAME, TARGET, true, Some(&operation)),
        ),
        Call::new(Method::POST, "/containers/new/stop", Value::Null).query("t", "60"),
        Call::new(Method::DELETE, "/containers/new", Value::Null).query("force", "true"),
        Call::new(
            Method::GET,
            "/containers/old/json",
            container("old", &format!("{NAME}-rollback"), ORIGINAL, false, None),
        ),
        Call::new(Method::POST, "/containers/old/rename", Value::Null).query("name", NAME),
        Call::new(Method::POST, "/containers/old/start", Value::Null).healthy(true),
    ]
}

fn update_calls(healthy: bool) -> Vec<Call> {
    let mut calls = gateway();
    calls.extend(pin());
    calls.extend([
        pull(),
        Call::new(
            Method::GET,
            "/images/ghcr.io/jhupo/ovload-gateway:v1.2.3/json",
            image(TARGET, "1.2.3"),
        ),
    ]);
    calls.extend(replace(
        "update",
        "ghcr.io/jhupo/ovload-gateway:v1.2.3",
        healthy,
    ));
    if healthy {
        calls
            .push(Call::new(Method::DELETE, "/containers/old", Value::Null).query("force", "true"));
    } else {
        calls.extend(restore("update"));
    }
    calls
}

#[tokio::test]
async fn update_recreates_the_gateway_on_both_networks() {
    let mut fixture = Fixture::new(update_calls(true)).await;
    fixture.command("update", Some("ghcr.io/jhupo/ovload-gateway:v1.2.3"));
    fixture.worker.poll().await.unwrap();
    assert_eq!(fixture.result("completed")["previousVersion"], "1.0.0");
    assert_eq!(
        fixture
            .path
            .join(".sidecar/rollback.json")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[tokio::test]
async fn unhealthy_update_restores_previous_container() {
    let mut fixture = Fixture::new(update_calls(false)).await;
    fixture.command("update", Some("ghcr.io/jhupo/ovload-gateway:v1.2.3"));
    fixture.worker.poll().await.unwrap();
    assert!(fixture.result("rolled_back")["previousVersion"].is_null());
}

#[tokio::test]
async fn rollback_uses_the_pinned_image_and_restart_uses_engine_restart() {
    let previous = SavedImage {
        id: TARGET.to_owned(),
        version: "0.9.0".to_owned(),
    };
    let mut calls = gateway();
    calls.extend(pin());
    calls.push(Call::new(Method::GET,
        "/images/ovload-gateway-rollback:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/json",
        image(TARGET, "0.9.0")));
    calls.extend(replace("rollback", &previous.reference(), true));
    calls.push(Call::new(Method::DELETE, "/containers/old", Value::Null).query("force", "true"));
    let mut fixture = Fixture::new(calls).await;
    fixture.worker.state.save_rollback(&previous).unwrap();
    fixture.command("rollback", None);
    fixture.worker.poll().await.unwrap();
    assert_eq!(fixture.result("completed")["previousVersion"], "1.0.0");

    let mut calls = gateway();
    calls.push(
        Call::new(Method::POST, "/containers/old/restart", Value::Null)
            .query("t", "60")
            .healthy(true),
    );
    let mut fixture = Fixture::new(calls).await;
    fixture.command("restart", None);
    fixture.worker.poll().await.unwrap();
    fixture.result("completed");
}

#[tokio::test]
async fn rejects_foreign_images_symlinks_and_docker_pull_errors() {
    let mut fixture = Fixture::new(Vec::new()).await;
    fixture.command("update", Some("ghcr.io/other/project:v1.2.3"));
    fixture.worker.poll().await.unwrap();
    fixture.result("failed");
    fs::rename(
        fixture.path.join("status.json"),
        fixture.path.join("target"),
    )
    .unwrap();
    symlink("target", fixture.path.join("command.json")).unwrap();
    fixture.worker.poll().await.unwrap();
    assert!(!fixture.path.join("command.json").exists());
    assert!(fixture.path.join("target").is_file());

    let mut calls = gateway();
    calls.extend(pin());
    let mut bad_pull = pull();
    bad_pull.response = Bytes::from_static(
        b"{\"status\":\"Pulling\"}\n{\"errorDetail\":{\"message\":\"denied\"}}\n",
    );
    calls.push(bad_pull);
    let mut fixture = Fixture::new(calls).await;
    fixture.command("update", Some("ghcr.io/jhupo/ovload-gateway:v1.2.3"));
    fixture.worker.poll().await.unwrap();
    fixture.result("failed");
}

#[tokio::test]
async fn restarts_with_an_uncommitted_transaction_restore_the_old_container() {
    let fixture = Fixture::new(restore("update")).await;
    let mut operation = Operation {
        operation_id: "sysop-update-1234-1".to_owned(),
        action: Action::Update,
        target_version: Some("1.2.3".to_owned()),
        requested_at: Utc::now(),
        events: Vec::new(),
    };
    fixture
        .worker
        .state
        .step(&mut operation, Step::Restarting, "Restarting")
        .unwrap();
    fixture
        .worker
        .state
        .save_transaction(&Transaction {
            old_id: "old".to_owned(),
            name: NAME.to_owned(),
            original: SavedImage {
                id: ORIGINAL.to_owned(),
                version: "1.0.0".to_owned(),
            },
            target_id: TARGET.to_owned(),
            committed: false,
            operation,
        })
        .unwrap();
    fixture.worker.recover().await.unwrap();
    assert_eq!(
        fixture.result("rolled_back")["operation"]["events"][0]["step"],
        "restarting"
    );
}

#[tokio::test]
async fn discovers_the_compose_project_from_its_own_container() {
    let fixture = Fixture::new(vec![Call::new(
        Method::GET,
        "/containers/sidecar-hostname/json",
        container("sidecar", "custom-updater-1", ORIGINAL, true, None),
    )])
    .await;
    let project = Engine::discover(&fixture.worker.engine.socket, Some("sidecar-hostname")).await;
    assert_eq!(project.as_deref(), Some("custom"));
    assert!(fixture.calls.lock().unwrap().is_empty());
}
