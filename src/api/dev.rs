//! 测试阶段的身份直登。
//!
//! 系统没有微信小程序登录渠道，玩家走 QQ 机器人（QQ openid 即身份，是否首次
//! 自动建号由 AUTO_CREATE_ACCOUNT 控制）。浏览器管理端在身份体系
//! 正式接入前，先开一条「填身份号即登录」的通道，让联盟内的人在手机、电脑上都能
//! 进来试用。
//!
//! 开关是 `DEV_LOGIN`（默认 0）。开启后**任何能访问到服务的人都能冒充任意身份，
//! 包括管理员**——这是刻意接受的代价，不是疏忽。因此：
//!
//! - 只在测试环境开，正式环境必须 `DEV_LOGIN=0`；
//! - 身份体系接入后这条通道整个关掉，`/dev/token` 返回 403；
//! - 前端登录门在 `DEV_LOGIN=1` 时会显示「测试阶段」提示条，提醒使用者当前没有真实鉴权。
//!
//! 只接受已存在的身份（账号 ID / 已有 openid / 部落标签），不做「凭空造账号」，
//! 免得试用人手滑打错一位数字就在库里多一条空账号。

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::Json;
use serde_json::Value;

use crate::api::ok_ok;
use crate::error::{AppError, AppResult};
use crate::extract::Params;
use crate::service::identity;
use crate::state::SharedState;

/// GET|POST /dev/token/?openid= 凭身份换 token
///
/// 入参三种写法：
/// - `#TAG`：取该部落第一个联络员的身份
/// - 纯数字：按账号 ID 查
/// - 其他：当作 openid 字符串，必须是已存在的账号
pub async fn dev_token(
    State(state): State<SharedState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    params: Params,
) -> AppResult<Json<Value>> {
    if !state.config.dev_login {
        return Err(AppError::Forbidden(
            "服务端未开启身份直登（DEV_LOGIN=0），请等待管理员开通".into(),
        ));
    }

    let raw = params.require_string("openid", "请输入身份号或部落标签")?;
    let account = identity::resolve_account(&state, &raw, false).await?;

    // 这条通道没有真鉴权，至少留下一行「谁从哪来」的记录，出问题能翻。
    tracing::info!(
        ip = %peer.ip(),
        input = %raw,
        account_id = account.id,
        account = %account.openid,
        "身份直登"
    );

    let mut payload = identity::build_session(&state, &account).await?;
    if let Some(map) = payload.as_object_mut() {
        // 前端据此显示「测试阶段，未经真实鉴权」的提示
        map.insert("dev".to_string(), Value::Bool(true));
    }

    Ok(ok_ok(payload))
}
