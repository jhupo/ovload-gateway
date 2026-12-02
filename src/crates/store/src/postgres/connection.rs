//! PostgreSQL 迁移屏障、连接池与会话级资源预算

use std::time::Duration;

use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use crate::{
    POSTGRES_IDLE_TRANSACTION_TIMEOUT, POSTGRES_LOCK_TIMEOUT, POSTGRES_STATEMENT_TIMEOUT,
    StoreError, StorePoolConfig, StoreResult, postgres_unavailable,
};

pub(crate) static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// 建立 PostgreSQL pool 并只执行冻结的 migration 集
pub async fn connect_and_migrate(
    database_url: &str,
    pool_config: StorePoolConfig,
) -> StoreResult<PgPool> {
    if database_url.trim().is_empty() {
        return Err(StoreError::InvalidData {
            source: None,
            entity: "PostgreSQL configuration",
            message: "database URL is empty".to_owned(),
        });
    }
    pool_config.validate()?;
    let connect_options = database_url
        .parse::<PgConnectOptions>()
        .map_err(|source| postgres_unavailable("parse PostgreSQL connection options", source))?;
    let migration_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            connect_options
                .clone()
                .application_name("codex-proxy-rs:migration"),
        )
        .await
        .map_err(|source| postgres_unavailable("connect PostgreSQL for migrations", source))?;
    let started = tokio::time::Instant::now();
    tracing::info!(target: "gateway_startup", "开始检查并执行数据库迁移");
    let result = {
        let migration = MIGRATOR.run(&migration_pool);
        tokio::pin!(migration);
        let progress_interval = Duration::from_secs(15);
        let mut progress = tokio::time::interval_at(started + progress_interval, progress_interval);
        progress.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                result = &mut migration => break result,
                _ = progress.tick() => {
                    // 迁移或迁移锁等待都不能被进度提示中断，不将已等待时间冒充完成比例
                    tracing::info!(target: "gateway_startup", elapsed_seconds = started.elapsed().as_secs(),
                        "数据库迁移仍在执行或等待锁，请等待完成，避免重复重启");
                }
            }
        }
    };
    if let Err(error) = result {
        migration_pool.close().await;
        tracing::error!(target: "gateway_startup", elapsed_seconds = started.elapsed().as_secs_f64(),
            "数据库迁移失败");
        return Err(postgres_unavailable("apply PostgreSQL migrations", error));
    }
    tracing::info!(target: "gateway_startup", elapsed_seconds = started.elapsed().as_secs_f64(),
        "数据库迁移检查完成");

    let config = effective_config(&migration_pool, pool_config).await;
    migration_pool.close().await;
    connect_pool(connect_options, config?, false).await
}

/// 帮助查询不执行迁移，并用连接默认只读事务阻止意外业务写入
pub(crate) async fn connect_read_only(
    database_url: &str,
    pool_config: StorePoolConfig,
) -> StoreResult<PgPool> {
    pool_config.validate()?;
    let options = database_url
        .parse::<PgConnectOptions>()
        .map_err(|source| postgres_unavailable("parse PostgreSQL connection options", source))?;
    let probe = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(pool_config.acquire_timeout())
        .connect_with(options.clone())
        .await
        .map_err(|source| postgres_unavailable("connect PostgreSQL to read pool limits", source))?;
    let config = effective_config(&probe, pool_config).await;
    probe.close().await;
    connect_pool(options, config?, true).await
}

async fn effective_config(
    probe: &PgPool,
    mut config: StorePoolConfig,
) -> StoreResult<StorePoolConfig> {
    // Ordinary slots, even when the deployment connects as a privileged role.
    // Negative role/database limits mean unlimited.
    let ceiling: i32 = sqlx::query_scalar(
        "select least(current_setting('max_connections')::int
                         - current_setting('superuser_reserved_connections')::int
                         - coalesce(current_setting('reserved_connections', true)::int, 0),
                      nullif(r.rolconnlimit, -1), nullif(d.datconnlimit, -1))
           from pg_roles r, pg_database d
          where r.rolname = current_user and d.datname = current_database()",
    )
    .fetch_one(probe)
    .await
    .map_err(|source| postgres_unavailable("read PostgreSQL connection limits", source))?;
    let configured = config.max_connections;
    config.max_connections = pool_limit(
        configured,
        ceiling,
        ovload_core::concurrency::sizing::database_pool_target(),
    )?;
    tracing::info!(target: "gateway_startup", configured, postgres_ceiling = ceiling, max_connections = config.max_connections, "PostgreSQL pool capacity");
    Ok(config)
}

fn pool_limit(configured: u32, ceiling: i32, target: u32) -> StoreResult<u32> {
    let available = u32::try_from(ceiling).unwrap_or(0);
    if available < 2 {
        return Err(StoreError::InvalidData {
            source: None,
            entity: "PostgreSQL configuration",
            message: "at least two ordinary PostgreSQL connections are required".to_owned(),
        });
    }
    Ok(if configured == 0 {
        // Leave ordinary slots available for monitoring, backups and maintenance.
        target.min((available - available.div_ceil(5)).max(2))
    } else {
        configured.min(available)
    })
}

async fn connect_pool(
    connect_options: PgConnectOptions,
    pool_config: StorePoolConfig,
    read_only: bool,
) -> StoreResult<PgPool> {
    let statement_timeout = postgres_duration_setting(POSTGRES_STATEMENT_TIMEOUT);
    let lock_timeout = postgres_duration_setting(POSTGRES_LOCK_TIMEOUT);
    let idle_in_transaction_session_timeout =
        postgres_duration_setting(POSTGRES_IDLE_TRANSACTION_TIMEOUT);
    let pool = PgPoolOptions::new()
        .max_connections(pool_config.max_connections)
        .acquire_timeout(std::time::Duration::from_secs(
            pool_config.acquire_timeout_seconds,
        ))
        .after_connect(move |connection, _metadata| {
            let statement_timeout = statement_timeout.clone();
            let lock_timeout = lock_timeout.clone();
            let idle_in_transaction_session_timeout = idle_in_transaction_session_timeout.clone();
            Box::pin(async move {
                sqlx::query(
                    "select set_config('statement_timeout', $1, false),
                            set_config('lock_timeout', $2, false),
                            set_config('idle_in_transaction_session_timeout', $3, false),
                            set_config('default_transaction_read_only', $4, false),
                            set_config('TimeZone', 'UTC', false)",
                )
                .bind(statement_timeout)
                .bind(lock_timeout)
                .bind(idle_in_transaction_session_timeout)
                .bind(if read_only { "on" } else { "off" })
                .execute(connection)
                .await?;
                Ok(())
            })
        })
        .connect_with(connect_options.application_name("codex-proxy-rs"))
        .await
        .map_err(|source| postgres_unavailable("connect PostgreSQL", source))?;
    Ok(pool)
}

fn postgres_duration_setting(duration: std::time::Duration) -> String {
    format!("{}ms", duration.as_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_sizing_obeys_postgres_and_explicit_limits() {
        assert_eq!(pool_limit(0, 97, 192).unwrap(), 77);
        assert_eq!(pool_limit(0, 97, 8).unwrap(), 8);
        assert_eq!(pool_limit(20, 97, 8).unwrap(), 20);
        assert_eq!(pool_limit(20, 5, 8).unwrap(), 5);
        assert_eq!(pool_limit(0, 2, 8).unwrap(), 2);
        assert!(pool_limit(0, 1, 8).is_err());
    }
}
