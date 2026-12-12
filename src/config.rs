//! 运行配置。全部通过环境变量覆盖，默认值保证本地开箱可跑。

use std::env;

#[derive(Debug, Clone)]
pub struct AllianceSource {
    /// 日志与错误文案里用的短名，例如 G、BZLM
    pub key: String,
    /// 上游接口地址，请求时拼接去掉 # 的标签
    pub base_url: String,
    /// 该联盟返回 OK 时写入 clans.alliance 的数值
    pub alliance_code: i16,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub database_url: String,
    pub db_max_connections: u32,
    pub jwt_secret: Vec<u8>,
    /// 兼容旧逻辑里的特殊身份号（旧代码写死 hscoc）：免绑定查轮次、免联络员登记。
    pub super_openid: String,
    /// 旧代码里可授予「添加时间/发布40时间」(4/8) 两项权限的特权身份号（写死 ochvo...FPk）。
    /// 老项目中它与 super_openid 是两个不同账号，迁移时不可合并。
    pub admin_super_openid: String,
    pub alliance_sources: Vec<AllianceSource>,
    pub alliance_timeout_ms: u64,
    /// 开启下一轮时冻结「多少天没有登记动作」的正常部落；未配置或配置非法时默认 60 天。
    pub clan_freeze_days: i64,
    pub redis_url: Option<String>,
    pub cors_allow_origin: String,
    /// Web 前端静态资源目录（相对启动目录）
    pub web_dir: String,
    /// 测试阶段身份直登开关：开启后 `/dev/token` 对任何来源可用，凭身份号即可换 token。
    /// 这不是鉴权，正式环境必须关闭。
    pub dev_login: bool,
    /// QQ 机器人服务凭证。机器人用请求头 `x-bot-key` 出示它来换取用户身份；
    /// 留空表示不开放 `/bot/*` 接口。
    pub bot_api_key: Option<String>,
    /// 是否「首次发问自动建号」：关闭（默认）时，未在 `qq_bindings` 中存在的 QQ
    /// 会在 `/bot/session` 收到注册提示，而不会自动建账号；开启时恢复旧行为。
    pub auto_create_account: bool,
}

fn var_or(key: &str, default: &str) -> String {
    env::var(key).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

/// 冻结天数必须是正整数，否则一次「开启下一轮」会把全部正常部落冻结。
fn parse_clan_freeze_days(raw: &str) -> i64 {
    match raw.parse::<i64>() {
        Ok(days) if days > 0 => days,
        _ => 60,
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        // JWT 密钥与旧版保持一致：md5(b"leinuococ").hexdigest() 作为 HMAC key，
        // 这样迁移期间旧客户端签发的 token 仍然可用。
        let default_secret = {
            use md5::{Digest, Md5};
            let mut hasher = Md5::new();
            hasher.update(b"leinuococ");
            hex::encode(hasher.finalize())
        };

        let sources = vec![
            AllianceSource {
                key: "G".to_string(),
                base_url: var_or("ALLIANCE_G_URL", "http://8.153.170.235/tag/"),
                alliance_code: var_or("ALLIANCE_G_CODE", "6").parse().unwrap_or(6),
            },
            AllianceSource {
                key: "BZLM".to_string(),
                base_url: var_or("ALLIANCE_BZLM_URL", "http://cocbzlm.group:8422/tag/"),
                alliance_code: var_or("ALLIANCE_BZLM_CODE", "4").parse().unwrap_or(4),
            },
        ];

        Ok(Self {
            bind: var_or("BIND", "0.0.0.0:8005"),
            database_url: var_or(
                "DATABASE_URL",
                "postgres://postgres:369@127.0.0.1:5432/om",
            ),
            db_max_connections: var_or("DB_MAX_CONNECTIONS", "20").parse().unwrap_or(20),
            jwt_secret: env::var("JWT_SECRET")
                .ok()
                .filter(|v| !v.is_empty())
                .map(|v| v.into_bytes())
                .unwrap_or_else(|| default_secret.into_bytes()),
            super_openid: var_or("SUPER_OPENID", "hscoc"),
            admin_super_openid: var_or("ADMIN_SUPER_OPENID", "ochvo5YXqzbwNGpRXkS6tUak9FPk"),
            alliance_sources: sources,
            alliance_timeout_ms: var_or("ALLIANCE_TIMEOUT_MS", "3000").parse().unwrap_or(3000),
            clan_freeze_days: parse_clan_freeze_days(&var_or("CLAN_FREEZE_DAYS", "60")),
            redis_url: env::var("REDIS_URL").ok().filter(|v| !v.is_empty()),
            cors_allow_origin: var_or("CORS_ALLOW_ORIGIN", "*"),
            web_dir: var_or("WEB_DIR", "web"),
            dev_login: matches!(
                var_or("DEV_LOGIN", "0").to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            bot_api_key: env::var("BOT_API_KEY")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            auto_create_account: matches!(
                var_or("AUTO_CREATE_ACCOUNT", "0").to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::parse_clan_freeze_days;

    #[test]
    fn clan_freeze_days_defaults_to_60_and_accepts_positive_config() {
        assert_eq!(parse_clan_freeze_days("60"), 60);
        assert_eq!(parse_clan_freeze_days("30"), 30);
        assert_eq!(parse_clan_freeze_days("1"), 1);
    }

    #[test]
    fn clan_freeze_days_falls_back_on_invalid_config() {
        for raw in ["", "0", "-1", "abc", "1.5", "  "] {
            assert_eq!(parse_clan_freeze_days(raw), 60, "raw={raw:?}");
        }
    }
}
