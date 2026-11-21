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
    ///
    /// 降级顺序（逐级牺牲表现力，但**绝不把 markdown 源码发给用户**）：
    /// 1. 原样发 markdown（含按钮）；
    /// 2. 去掉 keyboard 重试（按钮权限/格式问题）；
    /// 3. 去掉正文文字链 `<qqbot-cmd-*>` 重试——私聊对该标签的校验可能更严，
    ///    去掉后仍保住标题/加粗/分割线的 markdown 排版；
    /// 4. 以上都失败才转纯文本：用 `to_plain_text` 剥掉所有 markdown 标记与文字链标签。
    ///    旧实现在这里直接把 `content` 当纯文本发，用户看到的就是「## 身份号：xxx」
    ///    这种源码——这是明确要避免的。
    pub async fn send_markdown(
        &self,
        chat: &Chat,
        msg_id: Option<&str>,
        seq: i64,
        content: &str,
        keyboard: Option<&Value>,
    ) -> anyhow::Result<()> {
        let mut last_error = None;
        for mut payload in markdown_fallbacks(content, keyboard) {
            attach_passive(&mut payload, msg_id, seq);
            match self.post_json(&chat.message_path(), payload).await {
                Ok(_) => return Ok(()),
                Err(err) => {
                    tracing::warn!(error = %err, "消息发送失败，尝试下一级降级");
                    last_error = Some(err);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("消息所有发送方式均失败")))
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

/// 生成逐级降级的 payload 序列（只含消息内容，不含 `msg_id`/`msg_seq`）。
///
/// 抽成纯函数是为了离线验证最关键的约束：**最后一级必须是剥干净的纯文本，
/// 任何情况下都不能把 markdown 源码原样发给用户**。
fn markdown_fallbacks(content: &str, keyboard: Option<&Value>) -> Vec<Value> {
    let mut steps = Vec::with_capacity(4);

    // 1. 原样 markdown（可能带按钮）
    let mut first = json!({
        "msg_type": 2,
        "markdown": { "content": content },
    });
    if let Some(keyboard) = keyboard {
        first["keyboard"] = keyboard.clone();
    }
    steps.push(first);

    // 2. 去按钮重试（按钮权限/格式问题）
    if keyboard.is_some() {
        steps.push(json!({
            "msg_type": 2,
            "markdown": { "content": content },
        }));
    }

    // 3. 去文字链重试（私聊对 <qqbot-cmd-*> 的校验可能更严），保住 markdown 排版
    let stripped = crate::reply::strip_cmd_links(content);
    if stripped != content {
        steps.push(json!({
            "msg_type": 2,
            "markdown": { "content": stripped },
        }));
    }

    // 4. 最终兜底：可读纯文本，绝不带 markdown 标记
    steps.push(json!({
        "msg_type": 0,
        "content": crate::reply::to_plain_text(content),
    }));
    steps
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 降级链的最后一跳必须是纯文本，且正文里不能残留任何 markdown 源码标记。
    /// 这条测试锁死「用户永远看不到 markdown 源码」这个底线。
    #[test]
    fn last_fallback_is_plain_text_without_markdown_source() {
        let content = "## 身份号：42\n\n**部落甲**\n<qqbot-cmd-input text=\"查询部落%23AAA\" show=\"#AAA\" />";
        let steps = markdown_fallbacks(content, None);

        assert!(steps.len() >= 2, "至少要有 markdown 和纯文本两级");
        assert_eq!(steps[0]["msg_type"], 2, "第一级应是 markdown");

        let last = steps.last().unwrap();
        assert_eq!(last["msg_type"], 0, "最后一级应是纯文本");
        let text = last["content"].as_str().unwrap();
        assert!(!text.contains("##"), "标题标记泄漏：{text}");
        assert!(!text.contains("**"), "加粗标记泄漏：{text}");
        assert!(!text.contains("<qqbot-cmd-"), "文字链标签泄漏：{text}");
        assert!(text.contains("身份号：42"), "正文丢失：{text}");
        assert!(text.contains("#AAA"), "文字链的 show 丢失：{text}");
    }

    /// 带按钮 + 文字链时共四级；每一级都只能是 markdown 或干净纯文本。
    #[test]
    fn fallback_chain_covers_button_and_link_cases() {
        let content = "## 部落信息\n<qqbot-cmd-input text=\"查询部落%23AAA\" show=\"#AAA\" />";
        let keyboard = json!({ "content": { "rows": [] } });
        let steps = markdown_fallbacks(content, Some(&keyboard));

        assert_eq!(steps.len(), 4, "原样/去按钮/去文字链/纯文本 共四级");
        assert!(!steps[0].get("keyboard").is_none(), "第一级应带按钮");
        assert!(steps[1].get("keyboard").is_none(), "第二级应去掉按钮");
        for step in &steps[..3] {
            assert_eq!(step["msg_type"], 2, "前三级应保住 markdown 排版");
        }
        assert_eq!(steps[3]["msg_type"], 0);
    }
}
