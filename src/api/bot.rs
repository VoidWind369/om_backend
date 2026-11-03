//! QQ 机器人专用接口。
//!
//! 机器人进程过去直连 MySQL 查 `app_qq`、直连 Redis 存考试状态、并用写死的密钥
//! 自己签 JWT。这三点都不规范：绕过业务校验、把数据库账号散落在外部进程、
//! 密钥泄露即等于全站身份可伪造。
//!
//! 现在改成：
//! - 机器人只走 HTTP，凭服务凭证 `x-bot-key`（配置项 `BOT_API_KEY`）调用本模块；
//! - 由后端把「QQ 号」翻译成「绑定身份」，并签发短期用户 token；
//! - 机器人拿到 token 后调用其余业务接口，权限校验与小程序完全一致。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_ok};
use crate::auth::create_token;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{BotAuth, Params};
use crate::service::alliance::judge_tag_all_state;
use crate::state::SharedState;

/// GET /bot/session?qq=
///
/// 机器人每次收到指令时调用，换取该 QQ 用户对应的身份与短期 token。
/// 未绑定时 `bound=false`，机器人提示用户先绑定小程序。
pub async fn session(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let qq = params.require_string("qq", "缺少 QQ 号")?;

    let Some((_, account_id)) = db::qq_get(&state.pool, &qq).await? else {
        return Ok(ok_ok(json!({
            "bound": false,
            "account_id": Value::Null,
            "openid": Value::Null,
            "token": Value::Null,
        })));
    };

    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("数据不存在"))?;

    let token = create_token(&state.config, &account.openid)?;

    Ok(ok_ok(json!({
        "bound": true,
        "account_id": account.id,
        "openid": account.openid,
        "nickname": account.nickname,
        "token": token,
    })))
}

/// PUT /bot/band  QQ 侧绑定小程序
///
/// 与 `PUT /app/band/qqbot/` 的区别只有鉴权方式：那条路径要求调用方自己是
/// 待绑定的微信用户（`auth.openid`），QQ 机器人拿不到这个 token，因此改由
/// 服务凭证放行。安全性不变——仍然要求出示小程序里生成的 6 位验证码，
/// 而验证码只有该身份本人登录后才能拿到。
pub async fn band(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let qq = params.require_string("qq", "缺少 QQ 号")?;

    if let Some((_, account_id)) = db::qq_get(&state.pool, &qq).await? {
        return Err(AppError::biz(format!(
            "该QQ已绑定身份号【{account_id}】,可发送【解绑小程序】解除绑定~"
        )));
    }

    let account_id = params.require_i64("openid", "身份号不存在")?;
    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("身份号不存在"))?;

    let key = format!("openid_code_{}", account.openid);
    let cached = state.cache.get(&key).await.unwrap_or_default();
    let provided = params.string("code").unwrap_or_default();
    if cached.is_empty() || cached != provided {
        return Err(AppError::biz("验证码错误~"));
    }

    db::qq_bind(&state.pool, &qq, account.id).await?;
    state.cache.delete(&key).await;

    Ok(ok(json!({
        "account_id": account.id,
        "openid": account.openid,
    })))
}

/// GET /bot/clan?tag=
///
/// 未绑定小程序的 QQ 用户也能查部落。`GET /user/` 要求登录态，而这类用户
/// 恰恰没有身份，所以单开一条只读通道；返回结构与 `/user/` 完全一致。
pub async fn clan(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let check = judge_tag_all_state(&state, &tag).await?;
    let clan = check.clan.ok_or_else(|| AppError::biz("数据不存在"))?;
    Ok(ok_ok(crate::api::clans::clan_payload(&state, &clan).await?))
}
