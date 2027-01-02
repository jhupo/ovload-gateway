// Modified for Ovload on 2026-10-27: workspace integration.

//! 完成连接、迁移与 hydration 的 Store 能力集合与启动屏障

use ovload_core::account::ProviderAccountStore;
use ovload_core::provider_ports::ProviderCooldownPort;

use super::*;

struct OsLocker {
    accounts: Arc<dyn ProviderAccountStore>,
    in_flight: Arc<std::sync::Mutex<std::collections::HashSet<ovload_core::account::ProviderAccountId>>>,
}

impl std::fmt::Debug for OsLocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OsLocker")
    }
}

impl ovload_core::account::AccountOsLocker for OsLocker {
    fn try_lock_auto_os_persona(
        &self,
        id: &ovload_core::account::ProviderAccountId,
        os: ovload_core::account::ClientOsFamily,
    ) {
        let in_flight = Arc::clone(&self.in_flight);
        if !in_flight.lock().unwrap_or_else(|err| err.into_inner()).insert(id.clone()) {
            return;
        }
        let accounts = Arc::clone(&self.accounts);
        let id = id.clone();
        tokio::spawn(async move {
            let result = accounts.try_lock_auto_os_persona(&id, os).await;
            in_flight.lock().unwrap_or_else(|err| err.into_inner()).remove(&id);
            if result.is_err() {
                tracing::warn!(account_id = id.as_str(), "Failed to lock account OS persona");
            }
        });
    }
}

/// 已完成连接、迁移与 hydration 的 Store 能力集合
pub struct StoreBundle {
    monitoring: Arc<dyn ovload_admin::ports::monitoring::MonitoringStore>,
    diagnostics: Arc<dyn ovload_core::diagnostics::OperationalDiagnostics>,
    admin_ports: AdminStorePorts,
    core_ports: CoreStorePorts,
    retail_billing: Arc<dyn ovload_core::billing::RetailBillingPort>,
    provider_ports: ProviderStorePorts,
    retention: Arc<dyn ovload_admin::ports::retention::RetentionStore>,
    worker_leader_lease: Arc<dyn WorkerLeaderLeasePort>,
    health_probes: Vec<Arc<dyn HealthProbe>>,
    worker_contributions: Vec<WorkerContribution>,
    command_writers: Option<CommandStoreWriters>,
    command_drain: Option<CommandStoreDrain>,
    analytics: postgres::PgRequestAnalyticsRepository,
}

impl StoreBundle {
    pub fn monitoring(&self) -> Arc<dyn ovload_admin::ports::monitoring::MonitoringStore> {
        self.monitoring.clone()
    }
    #[must_use]
    pub fn diagnostics(&self) -> Arc<dyn ovload_core::diagnostics::OperationalDiagnostics> {
        self.diagnostics.clone()
    }

    #[must_use]
    pub fn admin_ports(&self) -> AdminStorePorts {
        self.admin_ports.clone()
    }

    #[must_use]
    pub fn core_ports(&self) -> CoreStorePorts {
        self.core_ports.clone()
    }

    #[must_use]
    pub fn retail_billing(&self) -> Arc<dyn ovload_core::billing::RetailBillingPort> {
        self.retail_billing.clone()
    }

    #[must_use]
    pub fn provider_ports(&self) -> ProviderStorePorts {
        self.provider_ports.clone()
    }

    #[must_use]
    pub fn retention(&self) -> Arc<dyn ovload_admin::ports::retention::RetentionStore> {
        Arc::clone(&self.retention)
    }

    #[must_use]
    pub fn worker_leader_lease(&self) -> Arc<dyn WorkerLeaderLeasePort> {
        Arc::clone(&self.worker_leader_lease)
    }

    #[must_use]
    pub fn health_probes(&self) -> Vec<Arc<dyn HealthProbe>> {
        self.health_probes.clone()
    }

    /// Provider 计价规则在应用组装阶段注入，Store 只负责持久化投影
    pub fn request_analytics_worker(
        &self,
        projector: Arc<dyn ovload_admin::ports::store::UsageBillingProjector>,
    ) -> StoreResult<WorkerContribution> {
        request_analytics_worker(self.analytics.clone().with_billing_projector(projector))
    }

    pub fn take_worker_contributions(&mut self) -> Vec<WorkerContribution> {
        std::mem::take(&mut self.worker_contributions)
    }

    /// 在插件命令真正执行前启动四个必要写泵；不注册任何后台业务 Worker
    pub fn start_command_line_writes(&mut self) -> Result<(), CommandStoreDrainError> {
        if self.command_drain.is_some() {
            return Err(CommandStoreDrainError);
        }
        let writers = self.command_writers.take().ok_or(CommandStoreDrainError)?;
        self.command_drain = Some(writers.start());
        Ok(())
    }

    /// 命令成功、失败或取消后有界排空账本、Key 使用与准入释放
    pub async fn shutdown_command_line_writes(&mut self) -> Result<(), CommandStoreDrainError> {
        match self.command_drain.take() {
            Some(drain) => drain.shutdown().await,
            None if self.command_writers.is_some() => Ok(()),
            None => Err(CommandStoreDrainError),
        }
    }
}

#[derive(Clone, Copy)]
enum StoreMode {
    Runtime,
    CommandLine,
}

/// 在返回 Bundle 前完成全部 Store 启动屏障
pub async fn initialize(config: StoreConfig) -> StoreResult<StoreBundle> {
    connect(config, false, StoreMode::Runtime).await
}

/// CLI 命令使用同一有界写队列，但不贡献恢复、保留、leader 或维护 Worker
pub async fn initialize_command_line(config: StoreConfig) -> StoreResult<StoreBundle> {
    connect(config, false, StoreMode::CommandLine).await
}

/// Operator identity commands require PostgreSQL only, without plugin recovery
/// or the runtime's Redis connections, hydration, queues and background tasks.
pub async fn initialize_identity(
    mut config: StoreConfig,
) -> StoreResult<Arc<dyn ovload_admin::ports::identity::IdentityStore>> {
    config.validate_resolved()?;
    let pool = postgres::connect_and_migrate(&config.database_url()?, config.pool).await?;
    Ok(Arc::new(postgres::PgIdentityStore::new(pool)))
}

/// Explicit offline operator provisioning requires only PostgreSQL.
pub async fn initialize_management_security(
    mut config: StoreConfig,
) -> StoreResult<Arc<dyn ovload_admin::ports::management_security::ManagementSecurityStore>> {
    config.validate_resolved()?;
    let pool = postgres::connect_and_migrate(&config.database_url()?, config.pool).await?;
    Ok(Arc::new(postgres::PgManagementSecurityStore::new(pool)))
}

/// 读取现有安装描述，不迁移数据库；该 Bundle 的 PostgreSQL 连接默认只读
pub async fn initialize_read_only(config: StoreConfig) -> StoreResult<StoreBundle> {
    connect(config, true, StoreMode::Runtime).await
}

async fn connect(
    mut config: StoreConfig,
    read_only: bool,
    mode: StoreMode,
) -> StoreResult<StoreBundle> {
    const REDIS_NAMESPACE: &str = "codex-proxy-rs";

    config.validate_resolved()?;
    let database_url = config.database_url()?;
    let credential_cipher =
        postgres::ProviderCredentialCipher::load(config.provider_credential_key_file.clone())
            .await?;
    let pool = if read_only {
        postgres::connect_read_only(&database_url, config.pool).await?
    } else {
        postgres::connect_and_migrate(&database_url, config.pool).await?
    };
    config.pool.max_connections = pool.options().get_max_connections();
    let observability_query_budget = postgres::ObservabilityQueryBudget::try_new(
        config.pool.observability_max_connections(),
        config.pool.acquire_timeout(),
        config.pool.observability_timeout(),
    )?;
    if !read_only {
        credential_cipher.prepare_storage(&pool).await?;
    }
    let redis_client = ::redis::Client::open(config.redis_url()?)
        .map_err(|source| redis_unavailable("create Redis client", source))?;
    let redis_connection = redis_client
        .get_connection_manager()
        .await
        .map_err(|source| redis_unavailable("connect Redis manager", source))?;

    let provider_accounts = Arc::new(postgres::PgProviderAccountRepository::new(
        pool.clone(),
        credential_cipher.clone(),
    ));
    let cooldowns = Arc::new(redis::RedisCredentialCooldownRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);
    let account_store: Arc<dyn ProviderAccountStore> = provider_accounts;

    let credential_leases =
        redis::RedisCredentialLeaseRepository::new(redis_connection.clone(), REDIS_NAMESPACE)?;
    let admin_account_runtime = Arc::new(redis::RedisAdminAccountRuntimeStore::new(
        cooldowns.as_ref().clone(),
        credential_leases.clone(),
    ));
    let provider_leases = Arc::new(redis::RedisProviderLeaseCoordinator::new(
        credential_leases.clone(),
    ));
    let provider_session_affinity: Arc<
        dyn ovload_core::provider_ports::ProviderSessionAffinityPort,
    > = Arc::new(redis::RedisProviderSessionAffinityRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);
    let credential_state = Arc::new(redis::RedisCredentialStateRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);
    let artifact_profiles = Arc::new(redis::RedisProviderArtifactProfileRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);
    let runtime_policy = Arc::new(postgres::PgRuntimeSettingsRepository::new(pool.clone()));
    let oauth_pending = Arc::new(redis::RedisOAuthPendingFlowRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);

    let plugins = Arc::new(postgres::PgPluginStore::new(pool.clone()));
    if !read_only {
        plugins.recover_abandoned_state_transitions().await?;
    }
    let usage_data = Arc::new(postgres::PgUsageDataStore::new(
        pool.clone(),
        observability_query_budget.clone(),
    ));
    let model_keys = Arc::new(postgres::PgModelKeyStore::new(
        pool.clone(),
        credential_cipher.clone(),
    ));
    let retail_billing = Arc::new(postgres::PgRetailBillingStore::new(pool.clone()));
    let site_settings = Arc::new(postgres::PgSiteSettingsStore::new(pool.clone()));
    let commerce = Arc::new(postgres::PgCommerceStore::new(pool.clone()));
    let admin_ports = AdminStorePorts::new(
        AdminAccountStorePorts::new(
            Arc::new(postgres::PgAdminAccountStore::new(
                pool.clone(),
                Some(Arc::clone(&cooldowns) as Arc<dyn ProviderCooldownPort>),
                observability_query_budget.clone(),
                credential_cipher.clone(),
            )),
            admin_account_runtime,
            Arc::new(
                postgres::PgAccountGroupRepository::new(
                    pool.clone(),
                    observability_query_budget.clone(),
                )
                .with_timezone(config.timezone),
            ),
            Arc::new(postgres::PgProxyRepository::new(pool.clone())),
        ),
        Arc::new(AuthStoreAdapter {
            security: postgres::PgAdminSecurityAuditRepository::new(pool.clone()),
            settings: postgres::PgRuntimeSettingsRepository::new(pool.clone()),
            state: redis::RedisAuthStateRepository::new(redis_connection.clone(), REDIS_NAMESPACE)?,
        }),
        Arc::new(postgres::PgAdminClientKeyStore::new(pool.clone())),
        Arc::new(
            postgres::PgAdminObservabilityStore::new(
                pool.clone(),
                Some(credential_leases.clone()),
                Some(Arc::clone(&cooldowns) as Arc<dyn ProviderCooldownPort>),
                observability_query_budget.clone(),
            )
            .with_timezone(config.timezone),
        ),
        Arc::new(AdminSettingsStoreAdapter {
            control_plane: postgres::PgControlPlaneRepository::new(pool.clone()),
        }),
        backup_ports(pool.clone(), &config)?,
        plugins.clone(),
        plugins.clone(),
        plugins,
        usage_data,
        Arc::new(postgres::PgIdentityStore::new(pool.clone())),
        model_keys.clone(),
        Arc::new(postgres::PgBillingStore::new(pool.clone())),
        Arc::new(postgres::PgRetailPricingStore::new(pool.clone())),
        Arc::new(postgres::PgBillingOperationStore::new(pool.clone())),
        Arc::new(postgres::PgIdentityLifecycleStore::new(pool.clone())),
        Arc::new(postgres::PgManagementSecurityStore::new(pool.clone())),
        Arc::new(postgres::PgCustomerUsageStore::new(pool.clone())),
        site_settings.clone(),
        Arc::new(postgres::PgProfileAvatarStore::new(pool.clone())),
    )
    .with_legal(Arc::new(postgres::PgLegalStore::new(pool.clone())))
    .with_commerce(commerce)
    .with_application_settings(Arc::new(
        postgres::application_settings::PgApplicationSettings::new(
            pool.clone(),
            credential_cipher.clone(),
        ),
    ));

    let execution_repository = Arc::new(postgres::PgExecutionStore::new(pool.clone()));
    let (execution, execution_writer) =
        postgres::BufferedExecutionStore::new(Arc::clone(&execution_repository));
    let execution = Arc::new(execution);
    let diagnostics: Arc<dyn ovload_core::diagnostics::OperationalDiagnostics> = execution.clone();
    let (client_key_usage, client_key_usage_writer) =
        postgres::PgClientApiKeyUsageSink::new(pool.clone());
    let retention = Arc::new(postgres::PgRetentionRepository::new(pool.clone()));
    let admissions: Arc<dyn ovload_core::engine::admission::ClientAdmissionPort> =
        Arc::new(redis::RedisClientAdmissionRepository::new(
            redis_connection.clone(),
            REDIS_NAMESPACE,
            config.admission,
        )?);
    // Continuation affinity 是下一轮请求的路由事实，Core 必须直接等待 Redis 确认
    let continuation: Arc<dyn ovload_core::engine::continuation::NativeContinuationPort> = Arc::new(
        redis::RedisNativeContinuationRepository::new(redis_connection.clone(), REDIS_NAMESPACE)?,
    );
    let (admissions, admission_release_writer) =
        redis::BufferedClientAdmissionPort::new(admissions, diagnostics.clone());
    let (budgets, budget_writer) = postgres::BufferedClientBudgetStore::new(
        postgres::PgClientBudgetStore::new(pool.clone()).with_timezone(config.timezone),
        diagnostics.clone(),
    );
    let core_ports = CoreStorePorts::new(
        execution,
        model_keys,
        (
            Arc::new(admissions),
            Arc::new(postgres::PgClientAdmissionRecoveryRepository::new(
                pool.clone(),
            )),
        ),
        continuation,
        (
            Arc::new(postgres::PgRuntimeSnapshotRepository::new(pool.clone())),
            Arc::new(redis::RedisRuntimeChangeRepository::new(
                redis_client,
                REDIS_NAMESPACE,
            )?),
        ),
        Arc::new(client_key_usage),
        diagnostics.clone(),
    )
    .with_budget(Arc::new(budgets))
    .with_content_audit(Arc::new(
        postgres::PgContentAudit::new(pool.clone()).with_settings_cipher(credential_cipher.clone()),
    ))
    .with_session_affinity(Arc::clone(&provider_session_affinity))
    .with_os_locker(Arc::new(OsLocker {
        accounts: Arc::clone(&account_store),
        in_flight: Default::default(),
    }))
    .with_client_retry_store(Arc::new(redis::RedisClientRetryRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?));

    let thought_signatures = Arc::new(redis::RedisThoughtSignatureRepository::new(
        redis_connection.clone(),
        REDIS_NAMESPACE,
    )?);
    let gemini_metadata = Arc::new(postgres::PgGeminiAccountMetadataRepository::new(
        pool.clone(),
        credential_cipher,
    ));
    let provider_ports = ProviderStorePorts::new(
        account_store,
        provider_leases,
        provider_session_affinity,
        Arc::new(redis::RedisProviderSessionExclusionRepository::new(
            redis_connection.clone(),
            REDIS_NAMESPACE,
        )?),
        credential_state.clone(),
        artifact_profiles,
        credential_state,
        cooldowns,
        runtime_policy,
        oauth_pending,
        diagnostics.clone(),
    )
    .with_thought_signatures(thought_signatures)
    .with_gemini_metadata(gemini_metadata);
    let worker_leader_lease = Arc::new(redis::worker_lease::RedisWorkerLeaderLeasePort::new(
        credential_leases,
    ));
    let monitoring = Arc::new(postgres::monitoring::PgMonitoring {
        pool: pool.clone(),
        redis: redis_connection.clone(),
    });
    let health_probes: Vec<Arc<dyn HealthProbe>> = vec![
        Arc::new(PostgresHealthProbe::new(
            pool.clone(),
            config.pool.max_connections,
        )),
        Arc::new(RedisHealthProbe {
            connection: redis_connection,
        }),
    ];
    let (worker_contributions, command_writers) = match mode {
        StoreMode::Runtime => (
            store_worker_contributions(
                execution_repository,
                execution_writer,
                client_key_usage_writer,
                admission_release_writer,
                budget_writer,
                retail_billing.clone(),
            )?,
            None,
        ),
        StoreMode::CommandLine => (
            Vec::new(),
            Some(CommandStoreWriters {
                execution: execution_writer,
                client_key_usage: client_key_usage_writer,
                admission_release: admission_release_writer,
                budget: budget_writer,
            }),
        ),
    };
    let analytics = postgres::PgRequestAnalyticsRepository::new(pool, observability_query_budget);
    Ok(StoreBundle {
        monitoring,
        analytics,
        diagnostics,
        admin_ports,
        core_ports,
        retail_billing,
        provider_ports,
        retention,
        worker_leader_lease,
        health_probes,
        worker_contributions,
        command_writers,
        command_drain: None,
    })
}

/// 构造备份控制面的仓储、导出器与对象存储适配器
pub(crate) fn backup_ports(
    pool: sqlx::PgPool,
    config: &StoreConfig,
) -> StoreResult<BackupStorePorts> {
    let staging = Arc::new(backup::staging::StagingArea::open(
        config.backup_staging_dir().to_path_buf(),
        backup::staging::DEFAULT_MAX_ARCHIVE_BYTES,
    )?);
    let repository = Arc::new(postgres::PgBackupRepository::new(pool.clone()));
    let dump = Arc::new(backup::pg_dump::PgDumpAdapter::new(
        staging,
        config.database.url.clone(),
        config.database.password.clone(),
        pool.clone(),
    ));
    let object_store = Arc::new(backup::s3::S3ObjectStoreAdapter::new());
    Ok(
        BackupStorePorts::new(repository, dump, object_store).with_extensions(Arc::new(
            backup::extensions::StorageExtensions::new(pool, config.clone()),
        )),
    )
}
