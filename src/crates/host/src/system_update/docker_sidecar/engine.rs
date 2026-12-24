use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use bytes::{Bytes, BytesMut};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{net::UnixStream, time::timeout};

use super::{
    Error,
    state::{SavedImage, Transaction},
};
use crate::system_update::docker::image_reference;

const API: &str = "/v1.44";
const PROJECT: &str = "com.docker.compose.project";
const SERVICE: &str = "com.docker.compose.service";
const REPLACEMENT: &str = "io.ovload.update.operation";
const MAX_RESPONSE: usize = 16 * 1024 * 1024;
const MAX_PULL_LINE: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
const PULL_TIMEOUT: Duration = Duration::from_secs(900);

pub(super) struct Engine {
    pub(super) socket: PathBuf,
    pub(super) project: String,
    pub(super) service: String,
}

impl Engine {
    pub(super) async fn discover(socket: &Path, hostname: Option<&str>) -> Option<String> {
        let hostname = hostname.filter(|name| valid_name(name))?;
        let engine = Self {
            socket: socket.to_owned(),
            project: String::new(),
            service: String::new(),
        };
        let container = timeout(Duration::from_secs(3), engine.container(hostname))
            .await
            .ok()?
            .ok()??;
        container
            .label(PROJECT)
            .filter(|value| valid_name(value))
            .map(str::to_owned)
    }

    pub(super) async fn gateway(&self) -> Result<Container, Error> {
        let filters = json!({"label": [
            format!("{PROJECT}={}", self.project), format!("{SERVICE}={}", self.service)
        ], "status": ["running"]})
        .to_string();
        let mut items: Vec<ContainerId> = self
            .json(
                Method::GET,
                "/containers/json",
                &[("filters", &filters)],
                None,
            )
            .await?;
        if items.len() != 1 {
            return Err("Exactly one running gateway container is required".into());
        }
        let id = items.pop().ok_or("Gateway container not found")?.id;
        let container = self
            .container(&id)
            .await?
            .ok_or("Gateway container disappeared")?;
        if !self.matches(&container) || !container.state.running || container.id != id {
            return Err("Gateway container does not match the selected Compose service".into());
        }
        Ok(container)
    }

    fn matches(&self, item: &Container) -> bool {
        [(PROJECT, &self.project), (SERVICE, &self.service)]
            .into_iter()
            .all(|(key, val)| item.label(key) == Some(val.as_str()))
    }

    async fn container(&self, id: &str) -> Result<Option<Container>, Error> {
        let id = segment(id);
        let path = format!("/containers/{id}/json");
        timeout(REQUEST_TIMEOUT, async {
            let response = self.request(Method::GET, &path, &[], None, false).await?;
            if response.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            Ok(Some(decode(response).await?))
        })
        .await?
    }

    pub(super) async fn image(&self, reference: &str) -> Result<Image, Error> {
        self.json(
            Method::GET,
            &format!("/images/{}/json", segment(reference)),
            &[],
            None,
        )
        .await
    }

    pub(super) async fn pin(&self, id: &str) -> Result<SavedImage, Error> {
        let hash = image_hash(id)?;
        let current = self.image(id).await?;
        if current.id != id {
            return Err("Current Docker image ID does not match".into());
        }
        let version = current
            .config
            .labels
            .get("org.opencontainers.image.version")
            .map(|version| version.strip_prefix('v').unwrap_or(version))
            .filter(|version| {
                crate::system_update::docker::canonical_tag(&format!("v{version}")).is_some()
            })
            .unwrap_or("local")
            .to_owned();
        self.mutate(
            Method::POST,
            &format!("/images/{}/tag", segment(id)),
            &[("repo", "ovload-gateway-rollback"), ("tag", hash)],
            None,
            &[],
        )
        .await?;
        Ok(SavedImage {
            id: id.to_owned(),
            version,
        })
    }

    pub(super) async fn pull(&self, repository: &str, tag: &str) -> Result<(), Error> {
        timeout(PULL_TIMEOUT, async {
            let mut response = self
                .request(
                    Method::POST,
                    "/images/create",
                    &[("fromImage", repository), ("tag", tag)],
                    None,
                    true,
                )
                .await?;
            success(response.status())?;
            let mut line = BytesMut::new();
            let mut received_progress = false;
            while let Some(frame) = response.body_mut().frame().await {
                if let Ok(data) = frame?.into_data() {
                    for item in data.split_inclusive(|byte| *byte == b'\n') {
                        if line.len() + item.len() > MAX_PULL_LINE {
                            return Err("Docker pull response line exceeds size limit".into());
                        }
                        line.extend_from_slice(item);
                        if item.last() == Some(&b'\n') {
                            received_progress |= check_pull_line(&line)?;
                            line.clear();
                        }
                    }
                }
            }
            received_progress |= check_pull_line(&line)?;
            if !received_progress {
                return Err("Docker pull returned no progress records".into());
            }
            Ok(())
        })
        .await?
    }

    pub(super) async fn restart(&self, id: &str) -> Result<(), Error> {
        self.mutate(
            Method::POST,
            &format!("/containers/{}/restart", segment(id)),
            &[("t", "60")],
            None,
            &[],
        )
        .await
    }

    async fn stop(&self, id: &str) -> Result<(), Error> {
        self.mutate(
            Method::POST,
            &format!("/containers/{}/stop", segment(id)),
            &[("t", "60")],
            None,
            &[StatusCode::NOT_MODIFIED],
        )
        .await
    }

    async fn start(&self, id: &str) -> Result<(), Error> {
        self.mutate(
            Method::POST,
            &format!("/containers/{}/start", segment(id)),
            &[],
            None,
            &[StatusCode::NOT_MODIFIED],
        )
        .await
    }

    async fn rename(&self, id: &str, name: &str) -> Result<(), Error> {
        self.mutate(
            Method::POST,
            &format!("/containers/{}/rename", segment(id)),
            &[("name", name)],
            None,
            &[],
        )
        .await
    }

    pub(super) async fn remove(&self, id: &str) -> Result<(), Error> {
        self.mutate(
            Method::DELETE,
            &format!("/containers/{}", segment(id)),
            &[("force", "true")],
            None,
            &[StatusCode::NOT_FOUND],
        )
        .await
    }

    pub(super) async fn replace(
        &self,
        tx: &Transaction,
        replacement: Replacement,
    ) -> Result<(), Error> {
        self.stop(&tx.old_id).await?;
        self.rename(&tx.old_id, &format!("{}-rollback", tx.name))
            .await?;
        let created: ContainerId = self
            .json(
                Method::POST,
                "/containers/create",
                &[("name", &tx.name)],
                Some(replacement.config),
            )
            .await?;
        for (name, endpoint) in replacement.other_networks {
            self.mutate(
                Method::POST,
                &format!("/networks/{}/connect", segment(&name)),
                &[],
                Some(json!({"Container": created.id, "EndpointConfig": endpoint})),
                &[],
            )
            .await?;
        }
        let item = self
            .container(&created.id)
            .await?
            .ok_or("Replacement container disappeared")?;
        if !self.is_replacement(&item, tx) || item.image != tx.target_id {
            return Err(
                "Replacement container or image does not match the requested update".into(),
            );
        }
        self.start(&created.id).await
    }

    fn is_replacement(&self, item: &Container, tx: &Transaction) -> bool {
        self.matches(item) && item.label(REPLACEMENT) == Some(tx.operation.operation_id.as_str())
    }

    pub(super) async fn restore(&self, tx: &Transaction) -> Result<(), Error> {
        if let Some(candidate) = self.container(&tx.name).await?
            && candidate.id != tx.old_id
        {
            if !self.is_replacement(&candidate, tx) {
                return Err("The gateway name is occupied by an unrelated container".into());
            }
            if candidate.state.running {
                self.stop(&candidate.id).await?;
            }
            self.remove(&candidate.id).await?;
        }
        let original = self
            .container(&tx.old_id)
            .await?
            .ok_or("Original gateway container is missing")?;
        if !self.matches(&original) || original.image != tx.original.id {
            return Err("Original gateway container does not match the updater journal".into());
        }
        if original.name()? != tx.name {
            self.rename(&tx.old_id, &tx.name).await?;
        }
        if !original.state.running {
            self.start(&tx.old_id).await?;
        }
        Ok(())
    }

    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<T, Error> {
        timeout(REQUEST_TIMEOUT, async {
            decode(self.request(method, path, query, body, false).await?).await
        })
        .await?
    }

    async fn mutate(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        accepted: &[StatusCode],
    ) -> Result<(), Error> {
        timeout(REQUEST_TIMEOUT, async {
            let result = self.request(method, path, query, body, false).await?;
            if accepted.contains(&result.status()) {
                return Ok(());
            }
            success(result.status())
        })
        .await?
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        registry: bool,
    ) -> Result<http::Response<Incoming>, Error> {
        let mut url = reqwest::Url::parse(&format!("http://docker{API}{path}"))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let target = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        let mut request = Request::builder()
            .method(method)
            .uri(target)
            .header(http::header::HOST, "docker")
            .header(http::header::CONNECTION, "close");
        let body = match body {
            Some(value) => {
                request = request.header(http::header::CONTENT_TYPE, "application/json");
                Bytes::from(serde_json::to_vec(&value)?)
            }
            None => Bytes::new(),
        };
        if registry {
            // Docker Engine expects a base64url-encoded registry auth object even for a public pull.
            request = request.header("X-Registry-Auth", "e30=");
        }
        let io = TokioIo::new(UnixStream::connect(&self.socket).await?);
        let (mut sender, connection) = hyper::client::conn::http1::handshake(io).await?;
        tokio::spawn(connection);
        Ok(sender.send_request(request.body(Full::new(body))?).await?)
    }
}

fn segment(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn success(status: StatusCode) -> Result<(), Error> {
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("Docker Engine returned HTTP {status}").into())
    }
}

async fn decode<T: DeserializeOwned>(response: http::Response<Incoming>) -> Result<T, Error> {
    success(response.status())?;
    let body = http_body_util::Limited::new(response.into_body(), MAX_RESPONSE)
        .collect()
        .await?;
    Ok(serde_json::from_slice(&body.to_bytes())?)
}

fn check_pull_line(line: &[u8]) -> Result<bool, Error> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let message: Value = serde_json::from_slice(line)?;
    if !message.is_object()
        || message.get("error").is_some()
        || message.get("errorDetail").is_some()
    {
        return Err("Docker Engine reported an image pull error".into());
    }
    Ok(true)
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub(super) fn valid_prefix(prefix: &str) -> Option<&str> {
    let without_tag = prefix.strip_suffix(":v")?;
    let (registry, repository) = without_tag.split_once('/')?;
    let reference = image_reference(registry, repository, "v0.0.0").ok()?;
    reference
        .trim_end_matches("0.0.0")
        .eq_ignore_ascii_case(prefix)
        .then_some(without_tag)
}

pub(super) fn image_hash(id: &str) -> Result<&str, Error> {
    id.strip_prefix("sha256:")
        .filter(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or_else(|| "Invalid Docker image ID".into())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContainerId {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Image {
    pub(super) id: String,
    config: ImageConfig,
}

#[derive(Deserialize)]
struct ImageConfig {
    #[serde(rename = "Labels", default, deserialize_with = "nullable_map")]
    labels: BTreeMap<String, String>,
}

fn nullable_map<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(Option::<BTreeMap<String, String>>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Container {
    pub(super) id: String,
    name: String,
    pub(super) image: String,
    config: Value,
    host_config: Value,
    network_settings: NetworkSettings,
    state: ContainerState,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NetworkSettings {
    networks: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContainerState {
    running: bool,
}

pub(super) struct Replacement {
    config: Value,
    other_networks: Vec<(String, Value)>,
}

impl Container {
    fn label(&self, key: &str) -> Option<&str> {
        self.config.get("Labels")?.get(key)?.as_str()
    }

    pub(super) fn name(&self) -> Result<&str, Error> {
        self.name
            .strip_prefix('/')
            .filter(|name| valid_name(name))
            .ok_or_else(|| "Invalid gateway container name".into())
    }

    pub(super) fn replacement(
        &self,
        image: &str,
        operation_id: &str,
    ) -> Result<Replacement, Error> {
        let mut config = self.config.clone();
        let config_fields = config
            .as_object_mut()
            .ok_or("Docker container Config is missing")?;
        config_fields.insert("Image".to_owned(), json!(image));
        config_fields
            .get_mut("Labels")
            .and_then(Value::as_object_mut)
            .ok_or("Docker Compose labels are missing")?
            .insert(REPLACEMENT.to_owned(), json!(operation_id));
        config_fields.insert("HostConfig".to_owned(), self.host_config.clone());

        let mut networks: BTreeMap<_, _> = self
            .network_settings
            .networks
            .iter()
            .map(|(name, endpoint)| {
                let clean: serde_json::Map<_, _> = ["Aliases", "Links", "IPAMConfig"]
                    .into_iter()
                    .filter_map(|key| Some((key.to_owned(), endpoint.get(key)?.clone())))
                    .collect();
                (name.clone(), Value::Object(clean))
            })
            .collect();
        let primary = self
            .host_config
            .get("NetworkMode")
            .and_then(Value::as_str)
            .filter(|network| networks.contains_key(*network))
            .or_else(|| networks.keys().next().map(String::as_str))
            .ok_or("Gateway has no Docker networks")?
            .to_owned();
        let endpoint = networks
            .remove(&primary)
            .ok_or("Primary gateway network is missing")?;
        let endpoints = BTreeMap::from([(primary, endpoint)]);
        config_fields.insert(
            "NetworkingConfig".to_owned(),
            json!({"EndpointsConfig": endpoints}),
        );
        Ok(Replacement {
            config,
            other_networks: networks.into_iter().collect(),
        })
    }
}
