//! 机器人运行配置。
//!
//! 全部来自环境变量，避免把 appid/secret/数据库口令写进仓库。
//! 启动时 `dotenvy` 会从当前目录向上查找 `.env`，因此从仓库根目录
//! `cargo run -p om_qqbot` 即可复用服务端那份 `.env`。

use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    /// QQ 开放平台机器人 appid
    pub qq_app_id: String,
    /// QQ 开放平台机器人 secret
    pub qq_app_secret: String,
    /// 网关订阅的事件位。群聊 + 单聊消息 = 1 << 25（33554432）
    pub qq_intents: u64,
    /// om_backend 地址，例如 http://127.0.0.1:8005
    pub backend_base: String,
    /// 机器人服务凭证，需与后端 BOT_API_KEY 一致
    pub bot_key: String,
    /// 调用后端接口超时（秒）
    pub backend_timeout_secs: u64,
    /// 只服务这些 QQ（openid）。留空表示不限制，用于灰度/本地自测
    pub allowed_qq: Vec<String>,
    /// 「指令」回复的图片：URL 或本地路径。留空则回文字菜单
    pub menu_image: Option<String>,
    /// 「查询日记」图片服务地址模板，支持 {tag} 与 {page} 占位。留空表示未部署
    pub diary_image: Option<String>,
    /// 测试标识：追加到每条回复末尾（独立一行），用于与生存环境的返回区分。
    /// 未配置时默认「【测试】」；显式置空（BOT_TEST_TAG=）则关闭，
    /// 关闭后输出与生存环境逐字一致。
    pub test_tag: Option<String>,
    /// 同时处理的指令上限，防止突发消息打满后端连接
    pub max_concurrency: usize,
}

fn var_or(key: &str, default: &str) -> String {
    env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn optional(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let qq_app_id = optional("QQ_APP_ID")
            .ok_or_else(|| anyhow::anyhow!("缺少环境变量 QQ_APP_ID"))?;
        let qq_app_secret = optional("QQ_APP_SECRET")
            .ok_or_else(|| anyhow::anyhow!("缺少环境变量 QQ_APP_SECRET"))?;
        let bot_key = optional("BOT_API_KEY")
            .ok_or_else(|| anyhow::anyhow!("缺少环境变量 BOT_API_KEY（需与后端一致）"))?;

        let allowed_qq = optional("BOT_ALLOWED_QQ")
            .map(|raw| {
                raw.split(',')
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            qq_app_id,
            qq_app_secret,
            qq_intents: var_or("QQ_INTENTS", "33554432").parse().unwrap_or(1 << 25),
            backend_base: var_or("OM_API_BASE", "http://127.0.0.1:8005")
                .trim_end_matches('/')
                .to_string(),
            bot_key,
            backend_timeout_secs: var_or("BOT_HTTP_TIMEOUT_SECS", "30").parse().unwrap_or(30),
            allowed_qq,
            menu_image: optional("BOT_MENU_IMAGE"),
            diary_image: optional("BOT_DIARY_IMAGE"),
            // 未配置 = 默认开启测试标识；显式写成空值 = 关闭（与生存环境逐字一致）
            test_tag: match env::var("BOT_TEST_TAG") {
                Ok(raw) => {
                    let tag = raw.trim().to_string();
                    if tag.is_empty() { None } else { Some(tag) }
                }
                Err(_) => Some("【测试】".to_string()),
            },
            max_concurrency: var_or("BOT_MAX_CONCURRENCY", "16").parse().unwrap_or(16),
        })
    }

    /// 该 QQ 是否允许使用机器人
    pub fn is_allowed(&self, qq: &str) -> bool {
        self.allowed_qq.is_empty() || self.allowed_qq.iter().any(|item| item == qq)
    }
}
