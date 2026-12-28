//! 身份、QQ 机器人绑定接口。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{envelope, ok};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{alliance_label, clan_status_label, result_label, record_status_label};
use crate::service::view::clan_brief;
use crate::state::SharedState;

/// GET /openid/ 当前身份与绑定的部落
pub async fn get_openid(
    State(state): State<SharedState>,
    auth: AuthUser,
) -> AppResult<Json<Value>> {
    let account = db::account_get_by_openid(&state.pool, &auth.openid)
        .await?
        .ok_or_else(|| AppError::biz("数据不存在"))?;

    let clans = db::clan_list_by_account(&state.pool, &auth.openid).await?;
    let mut users = Vec::with_capacity(clans.len());
    for clan in &clans {
        users.push(json!({
            "name": clan.name,
            "tag": clan.tag,
            "union": alliance_label(clan.alliance),
            "state": clan_status_label(clan.status),
        }));
    }

    // Web 端需要在不重新登录的前提下判断按钮权限与「是否已绑定正常部落」，
    // 这里补两个字段；旧客户端只读它认识的字段，不受影响。
    let permissions = match db::admin_get_by_openid(&state.pool, &auth.openid).await? {
        Some(admin) => db::admin_permission_ids(&state.pool, admin.account_id).await?,
        None => Vec::new(),
    };

    Ok(Json(json!({
        "code": true,
        "msg": "Ok",
        "data": {
            "id": account.id,
            "name": account.nickname,
            "user": users,
            "admin_power": permissions,
            "is_lock": db::account_has_normal_clan(&state.pool, &auth.openid).await?,
        }
    })))
}

/// POST /openid/delete/ 过滤出「未绑定正常部落」的身份号
pub async fn check_openids(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let items: Vec<String> = match params.get("list") {
        Some(Value::String(raw)) => {
            serde_json::from_str(raw).map_err(|_| AppError::biz("参数错误"))?
        }
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => return Err(AppError::biz("参数错误")),
    };

    let mut result = Vec::new();
    for item in items {
        let bound: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM accounts a JOIN clan_contacts ct ON ct.account_id = a.id \
             JOIN clans c ON c.tag = ct.clan_tag \
             WHERE a.openid = $1 AND c.status = 0 LIMIT 1",
        )
        .bind(&item)
        .fetch_optional(&state.pool)
        .await?;
        if bound.is_none() {
            result.push(item);
        }
    }

    Ok(ok(Value::Array(result.into_iter().map(Value::String).collect())))
}

/// GET /qq/one/?qq= QQ 机器人查询绑定关系（公开）
///
/// 传 `id` 时按身份号直查（「查询身份#身份号」），不传则按 QQ 号查（「我的身份」）。
/// 两种入口返回结构完全一致，机器人侧复用同一套排版。
pub async fn qq_detail(State(state): State<SharedState>, params: Params) -> AppResult<Json<Value>> {
    let account = (if let Some(id) = params.i64("id") {
        db::account_get_by_id(&state.pool, id).await?
    } else {
        let qq = params.require_string("qq", "数据不存在")?;
        let Some((_, account_id)) = db::qq_get(&state.pool, &qq).await? else {
            return Err(AppError::biz("数据不存在"));
        };
        db::account_get_by_id(&state.pool, account_id).await?
    })
    .ok_or_else(|| AppError::biz("数据不存在"))?;

    let clans = db::clan_list_by_account(&state.pool, &account.openid).await?;
    let round = db::round_current_open(&state.pool).await?;

    let mut users = Vec::with_capacity(clans.len());
    for clan in &clans {
        let now_record = match &round {
            Some(round) => match db::record_get(&state.pool, &clan.tag, round.id).await? {
                Some(record) => json!({
                    "state": record_status_label(record.status),
                    "result": result_label(record.result),
                    "reverse_count": record.reverse_count,
                    "opponent_clan": match record.opponent_tag.as_deref() {
                        Some(tag) => clan_brief(&state, tag).await?,
                        None => Value::Null,
                    },
                }),
                None => Value::Null,
            },
            None => Value::Null,
        };

        users.push(json!({
            "tag": clan.tag,
            "name": clan.name,
            "union": alliance_label(clan.alliance),
            "state": clan_status_label(clan.status),
            "now_record": now_record,
        }));
    }

    Ok(envelope(
        "Ok",
        json!({ "openid": { "id": account.id, "user": users } }),
    ))
}
