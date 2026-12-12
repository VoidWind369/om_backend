//! QQ 机器人专用接口。
//!
//! 机器人进程过去直连 MySQL 查 `app_qq`、直连 Redis 存考试状态、并用写死的密钥
//! 自己签 JWT。这三点都不规范：绕过业务校验、把数据库账号散落在外部进程、
//! 密钥泄露即等于全站身份可伪造。
//!
//! 现在改成：
//! - 机器人只走 HTTP，凭服务凭证 `x-bot-key`（配置项 `BOT_API_KEY`）调用本模块；
//! - 由后端把「QQ 号」翻译成「账号身份」并签发短期用户 token；
//! - 机器人拿到 token 后调用其余业务接口，权限校验与 Web 端完全一致。
//!
//! 身份模型：QQ 开放平台给的 openid（群内 member_openid / 单聊 user_openid）
//! 直接作为账号身份。是否「首次见到就自动建账号」由配置 `AUTO_CREATE_ACCOUNT`
//! 控制（默认关闭）：关闭时未注册的 QQ 会收到注册提示、需由管理员先建号；
//! 因此不再需要微信小程序、也不需要「验证码绑定」这一层——QQ 号本身就是身份。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::ok_ok;
use crate::auth::create_token;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{BotAuth, Params};
use crate::service::alliance::judge_tag_all_state;
use crate::state::SharedState;

/// GET /bot/session?qq=
///
/// 机器人每次收到指令时调用，换取该 QQ 用户对应的身份与短期 token。
/// QQ 号即身份：若 `qq_bindings` 已有记录则复用其账号；否则是否自动建号由
/// `AUTO_CREATE_ACCOUNT` 决定——开启时以该 QQ openid 新建账号并写入绑定关系
/// （返回 `created=true`），关闭时直接返回注册提示、不建号。
pub async fn session(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let qq = params.require_string("qq", "缺少 QQ 号")?;

    let (account_id, created) = match db::qq_get(&state.pool, &qq).await? {
        Some((_, account_id)) => (account_id, false),
        None => {
            if state.config.auto_create_account {
                let account = db::account_create(&state.pool, &qq).await?;
                db::qq_bind(&state.pool, &qq, account.id).await?;
                (account.id, true)
            } else {
                return Err(AppError::biz(
                    "这个 QQ 还没有账号，请先联系管理员创建后再使用~",
                ));
            }
        }
    };

    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("数据不存在"))?;

    let token = create_token(&state.config, &account.openid)?;

    Ok(ok_ok(json!({
        "created": created,
        "account_id": account.id,
        "openid": account.openid,
        "nickname": account.nickname,
        "token": token,
    })))
}

/// GET /bot/clan?tag=
///
/// 未登录的 QQ 用户也能查部落。`GET /user/` 要求登录态，而这条只读通道
/// 用服务凭证放行；返回结构与 `/user/` 完全一致。
pub async fn clan(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let check = judge_tag_all_state(&state, &tag).await?;
    let Some(clan) = check.clan else {
        // 如实透传判定文案，禁止用「数据不存在」掩盖真实状态：
        // 上游不通 judge_tag_all_state 已报「X盟接口错误，联系管理」；
        // 走到这里说明上游正常但状态异常/多盟/寄生虫，msg 就是老项目 /tag/ 的原文。
        return Err(AppError::biz(check.msg));
    };
    Ok(ok_ok(crate::api::clans::clan_payload(&state, &clan).await?))
}

/// GET /bot/record?tag=&type=
///
/// 机器人本地渲染「对战日记」图片用的只读数据通道。与 `/record` 完全相同的
/// 筛选口径，但用服务凭证放行——查日记不需要用户先登录，与旧行为一致。
pub async fn record(
    State(state): State<SharedState>,
    _bot: BotAuth,
    params: Params,
) -> AppResult<Json<Value>> {
    let views = crate::api::records::list_record_views(&state, &params).await?;
    Ok(ok_ok(Value::Array(views)))
}
