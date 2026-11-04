//! 请求提取器。
//!
//! `Params` 同时接受 JSON body、表单 body 与 query string，并统一做类型转换，
//! 从而让 QQ 机器人（表单）、Web 前端（JSON）、后续接入方都能复用同一套接口。

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use serde_json::{Map, Value};

use crate::auth::verify_token;
use crate::error::{AppError, AppResult};
use crate::state::SharedState;

/// 已通过 token 校验的调用方身份（openid 字符串，与旧 `request.user` 一致）
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub openid: String,
}

fn extract_token(parts: &Parts) -> Option<String> {
    if let Some(value) = parts.headers.get("token") {
        if let Ok(text) = value.to_str() {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    if let Some(value) = parts.headers.get("authorization") {
        if let Ok(text) = value.to_str() {
            let lower = text.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("bearer ") {
                let start = text.len() - rest.len();
                return Some(text[start..].trim().to_string());
            }
        }
    }
    // 方便部分前端把 token 放在 query 里（仅读接口场景）
    parts.uri.query().and_then(|query| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            if key == "token" || key == "access_token" {
                Some(percent_decode(value))
            } else {
                None
            }
        })
    })
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

impl FromRequestParts<SharedState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_token(parts)
            .ok_or_else(|| AppError::unauthorized("您没有token"))?;
        let openid = verify_token(&state.config, &token)?;
        Ok(AuthUser { openid })
    }
}

/// 机器人服务凭证：请求头 `x-bot-key` 必须与 `BOT_API_KEY` 一致。
///
/// 机器人不再直连数据库、也不持有 JWT 密钥；它凭这个凭证向 `/bot/*` 说明
/// 「我是受信任的机器人进程」，再由后端为具体 QQ 用户签发短期 token。
#[derive(Debug, Clone)]
pub struct BotAuth;

fn constant_time_eq(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

impl FromRequestParts<SharedState> for BotAuth {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let expected = state
            .config
            .bot_api_key
            .as_deref()
            .ok_or_else(|| AppError::unauthorized("机器人接口未启用"))?;
        let provided = parts
            .headers
            .get("x-bot-key")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        if !constant_time_eq(provided, expected) {
            return Err(AppError::unauthorized("机器人凭证无效"));
        }
        Ok(BotAuth)
    }
}

/// 可选登录态：公开接口也能识别调用方（例如公开列表带不带 token 都行）
#[derive(Debug, Clone)]
pub struct MaybeAuth(pub Option<AuthUser>);

impl FromRequestParts<SharedState> for MaybeAuth {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let Some(token) = extract_token(parts) else {
            return Ok(MaybeAuth(None));
        };
        Ok(MaybeAuth(verify_token(&state.config, &token).ok().map(
            |openid| AuthUser { openid },
        )))
    }
}

/// 合并后的请求参数（query + body，body 优先）
#[derive(Debug, Clone, Default)]
pub struct Params {
    map: Map<String, Value>,
}

impl Params {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.map.get(key) {
            Some(Value::String(v)) => Some(v.clone()),
            Some(Value::Number(v)) => Some(v.to_string()),
            Some(Value::Bool(v)) => Some(v.to_string()),
            Some(Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        }
    }

    pub fn string_non_empty(&self, key: &str) -> Option<String> {
        self.string(key).filter(|v| !v.trim().is_empty())
    }

    pub fn i64(&self, key: &str) -> Option<i64> {
        match self.map.get(key) {
            Some(Value::Number(v)) => v.as_i64(),
            Some(Value::String(v)) => v.trim().parse().ok(),
            Some(Value::Bool(v)) => Some(if *v { 1 } else { 0 }),
            _ => None,
        }
    }

    pub fn f64(&self, key: &str) -> Option<f64> {
        match self.map.get(key) {
            Some(Value::Number(v)) => v.as_f64(),
            Some(Value::String(v)) => v.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn require_i64(&self, key: &str, msg: &str) -> AppResult<i64> {
        self.i64(key).ok_or_else(|| AppError::biz(msg))
    }

    pub fn require_string(&self, key: &str, msg: &str) -> AppResult<String> {
        self.string_non_empty(key)
            .ok_or_else(|| AppError::biz(msg))
    }

    pub fn insert(&mut self, key: &str, value: Value) {
        self.map.insert(key.to_string(), value);
    }
}

impl FromRequest<SharedState> for Params {
    type Rejection = AppError;

    async fn from_request(req: Request, _state: &SharedState) -> Result<Self, Self::Rejection> {
        let query = req.uri().query().unwrap_or("").to_string();
        let content_type = req
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        let body: Bytes = axum::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
            .await
            .map_err(|_| AppError::Validation("请求体读取失败".into()))?;

        let mut map = Map::new();

        // query 先放入，类型统一为字符串
        for (key, value) in form_pairs(&query) {
            map.insert(key, Value::String(value));
        }

        if !body.is_empty() {
            let parsed = if content_type.contains("json") {
                parse_json_body(&body)?
            } else if content_type.contains("x-www-form-urlencoded") {
                let text = String::from_utf8_lossy(&body).to_string();
                form_pairs(&text)
                    .into_iter()
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect()
            } else {
                // 未声明类型时先按 JSON，再按表单
                match parse_json_body(&body) {
                    Ok(v) => v,
                    Err(_) => {
                        let text = String::from_utf8_lossy(&body).to_string();
                        form_pairs(&text)
                            .into_iter()
                            .map(|(k, v)| (k, Value::String(v)))
                            .collect()
                    }
                }
            };
            for (key, value) in parsed {
                map.insert(key, value);
            }
        }

        Ok(Params { map })
    }
}

fn parse_json_body(body: &[u8]) -> AppResult<Map<String, Value>> {
    let value: Value = serde_json::from_slice(body)?;
    match value {
        Value::Object(map) => Ok(map),
        Value::Null => Ok(Map::new()),
        other => {
            let mut map = Map::new();
            map.insert("_".to_string(), other);
            Ok(map)
        }
    }
}

/// 解析 `a=1&b=2`，同时支持 `+` 与百分号编码
fn form_pairs(raw: &str) -> Vec<(String, String)> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    raw.split('&')
        .filter(|part| !part.is_empty())
        .filter_map(|part| {
            let (key, value) = match part.split_once('=') {
                Some((k, v)) => (k, v),
                None => (part, ""),
            };
            Some((percent_decode(key), percent_decode(value)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn decodes_utf8_percent_encoding() {
        assert_eq!(percent_decode("%23ABC"), "#ABC");
        assert_eq!(percent_decode("a+b"), "a b");
    }
}
