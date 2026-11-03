//! 身份、微信登录、QQ 机器人绑定接口。

use axum::extract::State;
use axum::Json;
use rand::Rng;
use serde_json::{json, Value};

use crate::api::{envelope, ok};
use crate::auth::create_token;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{alliance_label, clan_status_label, result_label, record_status_label};
use crate::service::view::clan_brief;
use crate::state::SharedState;

/// GET /app/token/?code= 微信小程序登录
pub async fn app_token(State(state): State<SharedState>, params: Params) -> AppResult<Json<Value>> {
    let code = params
        .string_non_empty("code")
        .ok_or_else(|| AppError::biz("缺少 code"))?;

    let response: Value = state
        .http
        .get("https://api.weixin.qq.com/sns/jscode2session")
        .query(&[
            ("grant_type", "authorization_code"),
            ("appid", state.config.wechat_appid.as_str()),
            ("secret", state.config.wechat_secret.as_str()),
            ("js_code", code.as_str()),
        ])
        .send()
        .await?
        .json()
        .await?;

    let openid = response
        .get("openid")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            let detail = response
                .get("errmsg")
                .and_then(|value| value.as_str())
                .unwrap_or("微信登录失败");
            AppError::biz(detail.to_string())
        })?
        .to_string();

    let account = db::account_create(&state.pool, &openid).await?;
    let permissions = match db::admin_get_by_openid(&state.pool, &openid).await? {
        Some(admin) => db::admin_permission_ids(&state.pool, admin.account_id).await?,
        None => Vec::new(),
    };
    let is_lock = db::account_has_normal_clan(&state.pool, &openid).await?;
    let token = create_token(&state.config, &openid)?;

    Ok(ok(json!({
        "token": token,
        "openid": account.id,
        "admin_power": permissions,
        "is_lock": is_lock,
    })))
}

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
    // 这里补两个字段；旧小程序只读它认识的字段，不受影响。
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

/// GET /app/band/qqbot/ 生成 QQ 绑定验证码
pub async fn bind_code(
    State(state): State<SharedState>,
    auth: AuthUser,
) -> AppResult<Json<Value>> {
    let code: u32 = rand::thread_rng().gen_range(100000..=999999);
    let key = format!("openid_code_{}", auth.openid);
    state
        .cache
        .set(&key, &code.to_string(), state.config.bind_code_ttl_secs)
        .await;

    Ok(ok(json!({ "code": code })))
}

/// PUT /app/band/qqbot/ 绑定或解绑 QQ
pub async fn bind_qq(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let qq = params.string_non_empty("qq").unwrap_or_default();
    let existing = db::qq_get(&state.pool, &qq).await?;

    if params.string("type").as_deref() == Some("delete") {
        if let Some((_, account_id)) = &existing {
            if let Some(account) = db::account_get_by_id(&state.pool, *account_id).await? {
                if account.openid == auth.openid {
                    db::qq_unbind(&state.pool, &qq).await?;
                    return Ok(Json(json!({
                        "code": true,
                        "msg": "",
                        "data": { "openid": account.id },
                    })));
                }
            }
        }
        return Err(AppError::biz("你没有绑定该qq"));
    }

    if let Some((_, account_id)) = existing {
        return Err(AppError::biz(format!(
            "已绑定身份号【{account_id}】,可发送【解绑小程序】解除绑定~"
        )));
    }

    let account_id = params.require_i64("openid", "身份号不存在")?;
    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("身份号不存在"))?;

    let key = format!("openid_code_{}", account.openid);
    let cached = state.cache.get(&key).await;
    let provided = params.string("code").unwrap_or_default();
    if cached.is_none() || cached.unwrap_or_default() != provided {
        return Err(AppError::biz("验证码错误~"));
    }

    db::qq_bind(&state.pool, &qq, account.id).await?;
    state.cache.delete(&key).await;

    Ok(Json(json!({ "code": true, "msg": "", "data": {} })))
}

/// GET /qq/one/?qq= QQ 机器人查询绑定关系（公开）
pub async fn qq_detail(State(state): State<SharedState>, params: Params) -> AppResult<Json<Value>> {
    let qq = params.require_string("qq", "数据不存在")?;
    let Some((_, account_id)) = db::qq_get(&state.pool, &qq).await? else {
        return Err(AppError::biz("数据不存在"));
    };

    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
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
