//! om_backend 客户端。
//!
//! 机器人所有数据都从这里取，绝不直连数据库：
//! - 用服务凭证 `x-bot-key` 调 `/bot/*` 换取「QQ 号 → 身份 + 用户 token」；
//! - 拿到 token 后调用业务接口，权限判定与 Web 端完全一致。

use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// 业务失败：直接把 msg 展示给用户
    #[error("{0}")]
    Biz(String),
    /// token 失效或机器人凭证不对
    #[error("身份验证失败")]
    Unauthorized,
    /// 网络/序列化等基础设施故障
    #[error("接口不可用: {0}")]
    Unavailable(String),
}

pub type BackendResult<T> = Result<T, BackendError>;

/// 一个 QQ 用户对应的登录态
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// 是否本次新建的账号（机器人可据此提示「已为你创建身份」）
    pub created: bool,
    pub account_id: Option<i64>,
    pub token: Option<String>,
}

#[derive(Clone)]
pub struct Backend {
    base: String,
    bot_key: String,
    http: reqwest::Client,
}

impl Backend {
    pub fn new(base: impl Into<String>, bot_key: impl Into<String>, timeout_secs: u64) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs.max(5)))
            .user_agent("om-qqbot/0.1")
            .build()
            .unwrap_or_default();
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            bot_key: bot_key.into(),
            http,
        }
    }

    /// 统一请求：GET 走 query，其余走表单，与后端 `Params` 提取器对齐
    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        params: &[(&str, String)],
    ) -> BackendResult<Value> {
        let url = format!("{}/{}", self.base, path.trim_start_matches('/'));
        let mut request = self.http.request(method.clone(), &url);

        if let Some(token) = token {
            request = request.header("token", token);
        } else {
            request = request.header("x-bot-key", &self.bot_key);
        }

        request = if method == Method::GET {
            request.query(params)
        } else {
            request.form(params)
        };

        let response = request
            .send()
            .await
            .map_err(|err| BackendError::Unavailable(err.to_string()))?;

        let status = response.status();
        let body: Value = response
            .json()
            .await
            .map_err(|err| BackendError::Unavailable(format!("响应解析失败: {err}")))?;

        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(BackendError::Unauthorized);
        }

        let ok = body.get("code").and_then(Value::as_bool).unwrap_or(false);
        if !ok {
            let msg = body
                .get("msg")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .unwrap_or("操作失败")
                .to_string();
            return Err(BackendError::Biz(msg));
        }

        Ok(body.get("data").cloned().unwrap_or(Value::Null))
    }

    /// 业务接口（带用户 token）
    pub async fn get(&self, path: &str, token: &str, params: &[(&str, String)]) -> BackendResult<Value> {
        self.call(Method::GET, path, Some(token), params).await
    }

    /// 业务接口（带用户 token），写操作用表单
    pub async fn submit(
        &self,
        method: Method,
        path: &str,
        token: &str,
        params: &[(&str, String)],
    ) -> BackendResult<Value> {
        self.call(method, path, Some(token), params).await
    }

    /// QQ 号 → 登录态
    pub async fn session(&self, qq: &str) -> BackendResult<Session> {
        let data = self
            .call(Method::GET, "bot/session", None, &[("qq", qq.to_string())])
            .await?;

        Ok(Session {
            created: data.get("created").and_then(Value::as_bool).unwrap_or(false),
            account_id: data.get("account_id").and_then(Value::as_i64),
            token: data.get("token").and_then(Value::as_str).map(str::to_string),
        })
    }

    /// 公开查部落（未登录用户也能用）
    pub async fn clan(&self, tag: &str) -> BackendResult<Value> {
        self.call(Method::GET, "bot/clan", None, &[("tag", tag.to_string())])
            .await
    }

    /// 为身份生成网站登录码（服务凭证）。返回 `(登录码, 有效期分钟数)`。
    pub async fn login_code(&self, account_id: i64) -> BackendResult<(String, i64)> {
        let data = self
            .call(
                Method::GET,
                "bot/login-code",
                None,
                &[("id", account_id.to_string())],
            )
            .await?;

        let code = data
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if code.is_empty() {
            return Err(BackendError::Unavailable("登录码为空".into()));
        }
        let ttl = data
            .get("expires_in_minutes")
            .and_then(Value::as_i64)
            .unwrap_or(5);
        Ok((code, ttl))
    }

    /// 对战日记数据（服务凭证只读，与 `/record` 同源）。机器人用它本地渲染图片。
    pub async fn record(&self, tag: &str, r#type: &str) -> BackendResult<Value> {
        self.call(
            Method::GET,
            "bot/record",
            None,
            &[("tag", tag.to_string()), ("type", r#type.to_string())],
        )
        .await
    }
}
