// Modified for Ovload on 2026-10-27: workspace integration.

//! 网关顶层配置的加载、路径解析与跨模块参数校验

use ovload_host::{ConfigError, HostConfig, LoadableConfig};
use serde::Deserialize;

const CONFIG_SCHEMA_VERSION: u32 = 1;
const IDENTITY_PUBLIC_ORIGIN_ENV: &str = "CPR_IDENTITY_PUBLIC_ORIGIN";

/// 顶层配置只组合各包拥有的配置段，不解释任何业务字段
/// 各启动配置忽略未知字段，允许升级时保留旧配置；已知字段仍按类型和业务约束校验
#[derive(Debug, Deserialize)]
pub struct GatewayConfig {
    schema_version: u32,
    #[serde(default)]
    pub(super) identity_oauth_config_file: Option<std::path::PathBuf>,
    #[serde(default)]
    pub(super) identity_smtp_config_file: Option<std::path::PathBuf>,
    pub(super) host: HostConfig,
    pub(super) store: ovload_store::StoreConfig,
    pub(super) admin: ovload_admin::AdminConfig,
    pub(super) api: ovload_api::ApiConfig,
    #[serde(default)]
    pub(super) openai: provider_openai::OpenAiConfig,
    #[serde(default)]
    pub(super) gemini: provider_gemini::GeminiConfig,
}

impl LoadableConfig for GatewayConfig {
    const EXTERNAL_SECTIONS: &'static [&'static str] = &["services"];

    fn resolve_and_validate(&mut self, source_dir: &std::path::Path) -> Result<(), ConfigError> {
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(ConfigError::InvalidField("schema_version"));
        }
        if let Some(origin) = optional_environment_value(IDENTITY_PUBLIC_ORIGIN_ENV)? {
            self.api.identity_public_origin = origin;
        }
        if let Some(path) = &mut self.identity_oauth_config_file
            && path.is_relative()
        {
            *path = source_dir.join(&*path);
        }
        if let Some(path) = &mut self.identity_smtp_config_file
            && path.is_relative()
        {
            *path = source_dir.join(&*path);
        }
        self.api
            .resolve_and_validate(source_dir)
            .map_err(|_| ConfigError::InvalidField("api"))?;
        self.host
            .resolve_and_validate(source_dir, &self.api.asset_directory)?;
        let runtime_data_dir = self.host.runtime_data_dir().to_path_buf();
        self.store.resolve_credential_key_path(source_dir);
        self.store
            .resolve_and_validate(&runtime_data_dir)
            .map_err(|_| ConfigError::InvalidField("store"))?;
        self.admin
            .resolve_and_validate(source_dir)
            .map_err(|_| ConfigError::InvalidField("admin"))?;
        self.openai
            .resolve_and_validate(&runtime_data_dir)
            .map_err(|_| ConfigError::InvalidField("openai"))?;
        self.gemini
            .configure_oauth_origin(&self.api.identity_public_origin);
        self.gemini
            .resolve_and_validate(&runtime_data_dir)
            .map_err(|_| ConfigError::InvalidField("gemini"))?;
        Ok(())
    }
}

fn optional_environment_value(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Err(ConfigError::InvalidEnvironment(name)),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::InvalidEnvironment(name)),
    }
}
