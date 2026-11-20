//! QQ 开放平台 OpenAPI v2 客户端。
//!
//! 只实现机器人真正用到的部分：取 access_token、取网关地址、发文本、
//! 用二进制直传发本地生成的 PNG。会话（网关）相关逻辑在 `super::gateway`。

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::Chat;

const API_BASE: &str = "https://api.sgroup.qq.com";
const TOKEN_URL: &str = "https://bots.qq.com/app/getAppAccessToken";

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

    /// 发送 markdown 消息（msg_type=2）。
    ///
    /// `msg_id` 为 `Some` 时是被动回复：带 `msg_id` + `msg_seq`，
    /// 必须在 5 分钟内（群）/ 60 分钟内（单聊）、且同一 `msg_id` 最多回复
    /// 5 次（群）/ 4 次（单），超出报 40034005 / 40034128。
    /// `msg_id` 为 `None` 时是主动消息：不带 `msg_id`/`msg_seq`，
    /// 受主动消息频控约束（单关系 20/qpm、每个好友每天 1000 条）。
    ///
    /// 平台约束：传了 markdown 后 `content`/`ark` 必须为空，所以 payload 不带 content 字段。
    /// `keyboard` 是可选的消息按钮（仅 markdown 支持）；带按钮失败时先去掉按钮重试
    /// markdown 保住排版，仍失败才降级为纯文本，保证回复不丢。
    pub async fn send_markdown(
        &self,
        chat: &Chat,
        msg_id: Option<&str>,
        seq: i64,
        content: &str,
        keyboard: Option<&Value>,
    ) -> anyhow::Result<()> {
        let mut payload = json!({
            "msg_type": 2,
            "markdown": { "content": content },
        });
        attach_passive(&mut payload, msg_id, seq);
        if let Some(keyboard) = keyboard {
            payload["keyboard"] = keyboard.clone();
        }

        if let Err(err) = self.post_json(&chat.message_path(), payload.clone()).await {
            tracing::warn!(error = %err, "markdown 发送失败，尝试重发");
            if keyboard.is_some() {
                let mut without_buttons = payload.clone();
                if let Some(fields) = without_buttons.as_object_mut() {
                    fields.remove("keyboard");
                }
                if self
                    .post_json(&chat.message_path(), without_buttons)
                    .await
                    .is_ok()
                {
                    return Ok(());
                }
            }
            let mut fallback = json!({
                "content": content,
                "msg_type": 0,
            });
            attach_passive(&mut fallback, msg_id, seq);
            self.post_json(&chat.message_path(), fallback).await?;
        }
        Ok(())
    }

    /// 发送机器人本地生成的 PNG：先按二进制直传上传拿 file_info，
    /// 再以富媒体消息（msg_type=7）发出。不需要公网图床，也不落盘。
    pub async fn send_image(
        &self,
        chat: &Chat,
        msg_id: Option<&str>,
        seq: i64,
        png: &[u8],
        // 测试标识，作为富媒体消息的可选文本；None 时 payload 与原来完全一致
        content: Option<&str>,
    ) -> anyhow::Result<()> {
        let mut payload = json!({ "file_type": 1, "srv_send_msg": false });
        binary_upload(&mut payload, "image.png", png)?;

        let uploaded = self.post_json(&chat.file_path(), payload).await?;
        let file_info = uploaded
            .get("file_info")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("上传图片未返回 file_info：{uploaded}"))?;

        let mut message = json!({
            "msg_type": 7,
            "media": { "file_info": file_info },
        });
        attach_passive(&mut message, msg_id, seq);
        if let Some(text) = content.filter(|text| !text.is_empty()) {
            message["content"] = json!(text);
        }
        self.post_json(&chat.message_path(), message).await?;
        Ok(())
    }
}

/// 被动回复才带 `msg_id` + `msg_seq`；主动消息两者都不带。
///
/// `msg_seq` 与 `msg_id` 联合去重，相同组合重复发送会失败（40054005），
/// 所以序号由调用方按同一条消息递增给出。
fn attach_passive(payload: &mut Value, msg_id: Option<&str>, seq: i64) {
    if let Some(msg_id) = msg_id {
        payload["msg_id"] = json!(msg_id);
        payload["msg_seq"] = json!(seq);
    }
}

/// QQ 富媒体「二进制直传」：`file_data` 是原始字节的 base64，
/// `file_name` 是二进制上传必填字段；官方限制二进制直传不超过 5MB。
fn binary_upload(payload: &mut Value, file_name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    const MAX: usize = 5 * 1024 * 1024;
    if bytes.len() > MAX {
        anyhow::bail!("图片 {} 字节超过二进制直传 5MB 上限", bytes.len());
    }
    payload["file_name"] = json!(file_name);
    payload["file_data"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
    Ok(())
}
