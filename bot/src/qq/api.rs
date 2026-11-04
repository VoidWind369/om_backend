//! QQ 开放平台 OpenAPI v2 客户端。
//!
//! 只实现机器人真正用到的部分：取 access_token、取网关地址、发文本、发图片。
//! 会话（网关）相关逻辑在 `super::gateway`。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::Chat;

const API_BASE: &str = "https://api.sgroup.qq.com";
const TOKEN_URL: &str = "https://bots.qq.com/app/getAppAccessToken";

/// 图片既可以是公网 URL（平台自己去拉），也可以是本地文件（base64 上传）。
/// 后者让部署不再依赖一台公网图床。
#[derive(Debug, Clone)]
pub enum ImageSource {
    Url(String),
    Path(PathBuf),
}

impl ImageSource {
    pub fn parse(spec: &str) -> Self {
        if spec.starts_with("http://") || spec.starts_with("https://") {
            Self::Url(spec.to_string())
        } else {
            Self::Path(PathBuf::from(spec))
        }
    }
}

struct CachedToken {
    value: String,
    expires_at: Instant,
}

pub struct Api {
    http: reqwest::Client,
    app_id: String,
    secret: String,
    token: Mutex<Option<CachedToken>>,
}

impl Api {
    pub fn new(app_id: impl Into<String>, secret: impl Into<String>) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("om-qqbot/0.1")
            .build()
            .unwrap_or_default();
        Arc::new(Self {
            http,
            app_id: app_id.into(),
            secret: secret.into(),
            token: Mutex::new(None),
        })
    }

    /// 取 access_token，提前 60 秒过期，避免边界上用到失效凭证
    pub async fn access_token(&self) -> anyhow::Result<String> {
        {
            let guard = self.token.lock().await;
            if let Some(cached) = guard.as_ref() {
                if cached.expires_at > Instant::now() {
                    return Ok(cached.value.clone());
                }
            }
        }

        let response = self
            .http
            .post(TOKEN_URL)
            .json(&json!({
                "appId": self.app_id,
                "clientSecret": self.secret,
            }))
            .send()
            .await?;

        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);

        let token = body
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "获取 access_token 失败（HTTP {status}）：{}",
                    body.get("message")
                        .or_else(|| body.get("msg"))
                        .and_then(Value::as_str)
                        .unwrap_or("未知错误")
                )
            })?
            .to_string();

        // expires_in 在文档里是字符串，实测也可能给数字，两种都收
        let expires_in = body
            .get("expires_in")
            .and_then(|value| {
                value
                    .as_u64()
                    .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
            })
            .unwrap_or(7200);

        let ttl = expires_in.saturating_sub(60).max(60);
        *self.token.lock().await = Some(CachedToken {
            value: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });

        Ok(token)
    }

    async fn authorized(&self, method: reqwest::Method, url: &str) -> anyhow::Result<reqwest::RequestBuilder> {
        let token = self.access_token().await?;
        // OpenAPI v2 的请求头前缀是 `QQBot`（旧的频道机器人 `Bot {appid}.{token}` 不适用）
        Ok(self
            .http
            .request(method, url)
            .header("Authorization", format!("QQBot {token}")))
    }

    /// 网关地址（每次重连都重新取，避免用到过期地址）
    pub async fn gateway_url(&self) -> anyhow::Result<String> {
        let response = self
            .authorized(reqwest::Method::GET, &format!("{API_BASE}/gateway"))
            .await?
            .send()
            .await?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        body.get("url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("获取网关地址失败（HTTP {status}）：{body}"))
    }

    async fn post_json(&self, path: &str, payload: Value) -> anyhow::Result<Value> {
        let url = format!("{API_BASE}{path}");
        let response = self
            .authorized(reqwest::Method::POST, &url)
            .await?
            .json(&payload)
            .send()
            .await?;

        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!("调用 {path} 失败（HTTP {status}）：{text}");
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// 发送纯文本（被动回复，必须在 5 分钟内、且同一 msg_id 最多 5 条）
    pub async fn send_text(
        &self,
        chat: &Chat,
        msg_id: &str,
        seq: i64,
        content: &str,
    ) -> anyhow::Result<()> {
        let payload = json!({
            "content": content,
            "msg_type": 0,
            "msg_id": msg_id,
            "msg_seq": seq,
        });
        self.post_json(&chat.message_path(), payload).await?;
        Ok(())
    }

    /// 发送图片：先上传拿 file_info，再以富媒体消息发出
    pub async fn send_image(
        &self,
        chat: &Chat,
        msg_id: &str,
        seq: i64,
        image: &ImageSource,
        // 测试标识，作为富媒体消息的可选文本；None 时 payload 与原来完全一致
        content: Option<&str>,
    ) -> anyhow::Result<()> {
        let mut payload = json!({ "file_type": 1, "srv_send_msg": false });
        match image {
            ImageSource::Url(url) => {
                payload["url"] = json!(url);
            }
            ImageSource::Path(path) => {
                let bytes = tokio::fs::read(path)
                    .await
                    .map_err(|err| anyhow::anyhow!("读取图片 {} 失败: {err}", path.display()))?;
                payload["file_data"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
            }
        }

        let uploaded = self.post_json(&chat.file_path(), payload).await?;
        let file_info = uploaded
            .get("file_info")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("上传图片未返回 file_info：{uploaded}"))?;

        let mut message = json!({
            "msg_type": 7,
            "media": { "file_info": file_info },
            "msg_id": msg_id,
            "msg_seq": seq,
        });
        if let Some(text) = content.filter(|text| !text.is_empty()) {
            message["content"] = json!(text);
        }
        self.post_json(&chat.message_path(), message).await?;
        Ok(())
    }
}
