//! 统一错误类型。
//!
//! 兼容旧版响应约定：
//! - 业务错误（旧 Django `DatabaseError`）返回 HTTP 200，body `{"code":false,"msg":...,"data":null}`；
//! - 认证失败返回 HTTP 401，body 同上；
//! - 参数校验失败返回 HTTP 400。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// 业务规则不满足，原样回给前端（对应旧 DatabaseError 文案）
    #[error("{0}")]
    Biz(String),
    /// 参数校验失败
    #[error("{0}")]
    Validation(String),
    /// 未登录 / token 失效
    #[error("{0}")]
    Unauthorized(String),
    /// 已登录但无权限
    #[error("{0}")]
    Forbidden(String),
    /// 服务内部错误，日志记录细节，前端只看到概要
    #[error("{0}")]
    Internal(String),
}

impl AppError {
    pub fn biz(msg: impl Into<String>) -> Self {
        Self::Biz(msg.into())
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::Unauthorized(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    fn status(&self) -> StatusCode {
        match self {
            AppError::Validation(_) => StatusCode::BAD_REQUEST,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Forbidden(_) => StatusCode::FORBIDDEN,
            _ => StatusCode::OK,
        }
    }

    fn message(&self) -> String {
        match self {
            AppError::Internal(detail) => {
                tracing::error!(error = %detail, "internal error");
                "系统错误!".to_string()
            }
            other => other.to_string(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = Json(json!({
            "code": false,
            "msg": self.message(),
            "data": serde_json::Value::Null,
        }));
        (status, body).into_response()
    }
}

impl From<sqlx::Error> for AppError {
    fn from(value: sqlx::Error) -> Self {
        match value {
            sqlx::Error::RowNotFound => AppError::Biz("数据不存在".into()),
            other => AppError::Internal(format!("db: {other}")),
        }
    }
}

impl From<reqwest::Error> for AppError {
    fn from(value: reqwest::Error) -> Self {
        AppError::Internal(format!("http: {value}"))
    }
}

impl From<serde_json::Error> for AppError {
    fn from(value: serde_json::Error) -> Self {
        AppError::Validation(format!("参数格式错误: {value}"))
    }
}

impl From<anyhow::Error> for AppError {
    fn from(value: anyhow::Error) -> Self {
        AppError::Internal(value.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
