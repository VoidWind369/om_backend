//! 运行时共享状态与缓存。
//!
//! 缓存默认进程内（单实例即可用），配置 `REDIS_URL` 后自动切到 Redis，
//! 多实例部署时验证码不会因负载均衡落到别的实例而失效。

use std::sync::Arc;
use std::time::Duration;

use moka::future::Cache as MokaCache;
use redis::aio::ConnectionManager;

use crate::config::Config;

#[derive(Clone)]
pub struct AppCache {
    memory: MokaCache<String, String>,
    redis: Option<ConnectionManager>,
}

impl AppCache {
    pub async fn new(cfg: &Config) -> Self {
        let memory = MokaCache::builder()
            .max_capacity(100_000)
            .time_to_live(Duration::from_secs(3600))
            .build();

        let redis = match cfg.redis_url.as_deref() {
            Some(url) => match redis::Client::open(url) {
                Ok(client) => match ConnectionManager::new(client).await {
                    Ok(manager) => {
                        tracing::info!("cache backend: redis");
                        Some(manager)
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "redis 连接失败，退回进程内缓存");
                        None
                    }
                },
                Err(err) => {
                    tracing::warn!(error = %err, "redis 配置无效，退回进程内缓存");
                    None
                }
            },
            None => {
                tracing::info!("cache backend: memory");
                None
            }
        };

        Self { memory, redis }
    }

    pub async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        if let Some(manager) = self.redis.clone() {
            let mut conn = manager;
            let result: redis::RedisResult<()> = redis::cmd("SET")
                .arg(key)
                .arg(value)
                .arg("EX")
                .arg(ttl_secs)
                .query_async(&mut conn)
                .await;
            if result.is_ok() {
                return;
            }
        }
        self.memory
            .insert(key.to_string(), value.to_string())
            .await;
    }

    pub async fn get(&self, key: &str) -> Option<String> {
        if let Some(manager) = self.redis.clone() {
            let mut conn = manager;
            let result: redis::RedisResult<Option<String>> =
                redis::cmd("GET").arg(key).query_async(&mut conn).await;
            match result {
                Ok(value) => return value,
                Err(err) => tracing::warn!(error = %err, "redis 读取失败，使用本地缓存"),
            }
        }
        self.memory.get(key).await
    }

    pub async fn delete(&self, key: &str) {
        if let Some(manager) = self.redis.clone() {
            let mut conn = manager;
            let _: redis::RedisResult<()> =
                redis::cmd("DEL").arg(key).query_async(&mut conn).await;
        }
        self.memory.remove(key).await;
    }
}

#[derive(Clone)]
pub struct AppState {
    pub pool: sqlx::PgPool,
    pub config: Arc<Config>,
    pub cache: AppCache,
    pub http: reqwest::Client,
}

impl AppState {
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(config.db_max_connections)
            .acquire_timeout(Duration::from_secs(5))
            .connect(&config.database_url)
            .await?;

        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(config.alliance_timeout_ms))
            .user_agent("om-backend/0.1")
            .build()?;

        let cache = AppCache::new(&config).await;

        Ok(Self {
            pool,
            config: Arc::new(config),
            cache,
            http,
        })
    }
}

pub type SharedState = Arc<AppState>;
