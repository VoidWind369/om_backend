//! 网站登录：身份号 + 登录码（验证码）。
//!
//! 两条接口：
//! - `GET|POST /bot/login-code?id=`：机器人私聊「登录」时调用（服务凭证鉴权），
//!   为指定身份生成 6 位登录码；
//! - `GET|POST /login`：网站登录门调用（公开），凭「身份号 + 登录码」换 token。
//!
//! 登录码不走明文日志：只在服务端按身份记录「谁在什么时候生成/登录成功」。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::ok_ok;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{BotAuth, Params};
use crate::service::{identity, login};
use crate::state::SharedState;

/// GET|POST /bot/login-code?id=
///
/// QQ 私聊机器人发送「登录」时由机器人调用，生成一次性登录码。
pub async fn issue_code(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let account_id = params.require_i64("id", "缺少身份号")?;
    let (code, ttl) = login::issue(&state, account_id).await?;

    tracing::info!(account_id, ttl_minutes = ttl, "生成网站登录码");

    Ok(ok_ok(json!({
        "code": code,
        "expires_in_minutes": ttl,
    })))
}

/// GET|POST /login?id=&code=
///
/// 网站登录门的唯一入口：身份号 + 登录码，校验通过后签发与其它端一致的 token。
pub async fn web_login(
    State(state): State<SharedState>,
    params: Params,
) -> AppResult<Json<Value>> {
    let raw_id = params.require_string("id", "请输入身份号")?;
    let code = params.require_string("code", "请输入登录码")?;

    // 网站只按身份号登录（不接受部落标签），格式不对一律回同一句，
    // 不额外暴露「这个身份号存在但码错了」之外的信息
    let Ok(account_id) = raw_id.trim().parse::<i64>() else {
        return Err(AppError::biz("身份号或登录码不正确"));
    };

    let Some(account) = db::account_get_by_id(&state.pool, account_id).await? else {
        return Err(AppError::biz("身份号或登录码不正确"));
    };

    login::verify(&state, account.id, &code).await?;

    tracing::info!(account_id = account.id, "网站登录成功");

    Ok(ok_ok(identity::build_session(&state, &account).await?))
}
