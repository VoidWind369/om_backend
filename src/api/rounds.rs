//! 轮次相关接口：查询当前轮、创建轮次、开启下一轮、发布 50 时间、懒人助手倒计时。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_msg, ok_ok};
use crate::auth::now_secs;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{now_cn, parse_datetime, round_id_from_datetime, Permission, Round};
use crate::service::authz::require_power;
use crate::state::SharedState;

pub fn round_json(round: &Round) -> Value {
    json!({
        "id": round.id,
        "time": round.starts_at.format("%Y/%m/%d %H:%M:%S").to_string(),
        "lock": !round.is_open,
        "judge": round.judge_high_wins,
    })
}

/// GET /time/ 查询当前轮次
///
/// 准入：超管 / 后台管理员（任意权限）/ 绑定里有正常部落。
/// 后台管理员必须放行——「开启下一轮」会冻结超过配置天数（默认 60 天）没动作的正常部落，
/// 管理员自己的部落被冻结后仍要能看轮次、开下一轮，否则运营后台直接显示「无轮次」。
pub async fn get_time(
    State(state): State<SharedState>,
    auth: AuthUser,
) -> AppResult<Json<Value>> {
    let is_super = auth.openid == state.config.super_openid;
    let is_admin = db::admin_get_by_openid(&state.pool, &auth.openid)
        .await?
        .is_some();
    if !is_super && !is_admin && !db::account_has_normal_clan(&state.pool, &auth.openid).await? {
        return Err(AppError::biz("绑定里无正常部落~"));
    }

    if let Some(account) = db::account_get_by_openid(&state.pool, &auth.openid).await? {
        db::round_view_log(&state.pool, account.id).await?;
    }

    let round = db::round_latest(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("暂无轮次"))?;
    Ok(ok_ok(round_json(&round)))
}

/// POST /time/ 设置开战时间
///
/// 语义对齐旧 `TimeSerializer.create`：
/// - 最新一轮**已开启**：另起下一轮，默认「未开启」。这一刻所有业务动作（登记、查询、
///   懒人助手）仍然落在上一轮，直到管理员手动点「开启下一轮」。
/// - 最新一轮**未开启**：还没开战，直接改这一轮的时间。
pub async fn create_time(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    require_power(&state, &auth.openid, Permission::AddRound).await?;

    let raw = params.require_string("time", "时间不能为空")?;
    let starts_at = parse_datetime(&raw).ok_or_else(|| AppError::biz("时间格式错误"))?;
    let next_id = round_id_from_datetime(starts_at);

    let latest = db::round_latest(&state.pool).await?;
    let (id, created) = match latest {
        // 未开启：直接改时间
        Some(current) if !current.is_open => {
            db::round_update_starts_at(&state.pool, current.id, starts_at).await?;
            (current.id, false)
        }
        // 已开启：新建下一轮（未开启）
        Some(current) => {
            if next_id < current.id {
                return Err(AppError::biz("下一轮的时间不能早于当前轮次"));
            }
            if next_id == current.id {
                // 轮次 id 就是日期，同一天只能有一轮，退化为修改本级时间
                db::round_update_starts_at(&state.pool, current.id, starts_at).await?;
                (current.id, false)
            } else if db::round_get(&state.pool, next_id).await?.is_some() {
                return Err(AppError::biz("该日期已有轮次，请换一个时间"));
            } else {
                db::round_insert(&state.pool, next_id, starts_at, !current.judge_high_wins).await?;
                (next_id, true)
            }
        }
        None => {
            db::round_insert(&state.pool, next_id, starts_at, false).await?;
            (next_id, true)
        }
    };

    let round = db::round_get(&state.pool, id)
        .await?
        .ok_or_else(|| AppError::biz("轮次保存失败"))?;
    let mut data = round_json(&round);
    data["created"] = json!(created);
    Ok(ok(data))
}

/// GET /time/lock/ 开启下一轮（同时冻结超过配置天数未活跃的正常部落）
pub async fn toggle_lock(
    State(state): State<SharedState>,
    auth: AuthUser,
) -> AppResult<Json<Value>> {
    require_power(&state, &auth.openid, Permission::AddRound).await?;

    let Some(round) = db::round_latest(&state.pool).await? else {
        return Ok(Json(json!({ "code": false, "msg": "暂无轮次，请先设置开战时间" })));
    };

    if round.is_open {
        return Ok(Json(
            json!({ "code": false, "msg": "最新一轮已是开启状态，改时间请直接保存新的开战时间" }),
        ));
    }

    db::clan_freeze_stale(&state.pool, state.config.clan_freeze_days).await?;
    db::round_set_open(&state.pool, round.id, true).await?;

    Ok(ok_msg("开启成功~"))
}

/// GET /time/jin/
pub async fn get_publish_time(
    State(state): State<SharedState>,
    _auth: AuthUser,
) -> AppResult<Json<Value>> {
    let round = db::round_latest(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("暂无轮次"))?;
    Ok(ok(json!({
        "id": round.id,
        "time": match round.published_at {
            Some(value) => json!(value.format("%Y-%m-%d %H:%M:%S").to_string()),
            None => json!("待发布"),
        }
    })))
}

/// POST /time/jin/ 发布 50 时间（仅未开启的轮次）
pub async fn publish_time(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    require_power(&state, &auth.openid, Permission::PublishTime).await?;

    let round = db::round_latest(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("暂无轮次"))?;

    if round.is_open {
        return Err(AppError::biz("新一轮50时间还未发布"));
    }

    let published = params
        .string_non_empty("time")
        .and_then(|value| parse_datetime(&value));
    db::round_set_published(&state.pool, round.id, published).await?;

    Ok(ok(json!({
        "id": round.id,
        "time": published.map(|v| v.format("%Y-%m-%d %H:%M:%S").to_string()),
    })))
}

/// GET /lanren/time/ 懒人助手倒计时（公开，带签名校验）
pub async fn lanren_time(
    State(state): State<SharedState>,
    params: Params,
) -> AppResult<Json<Value>> {
    use md5::{Digest, Md5};
    use serde_json::json as js;

    let tag = params.string_non_empty("tag").unwrap_or_default();
    let token = params.string_non_empty("token").unwrap_or_default();

    let reversed: String = tag.chars().rev().collect();
    let mut hasher = Md5::new();
    hasher.update(format!("{reversed}juzizhushou").as_bytes());
    let expected = hex::encode(hasher.finalize());
    if expected != token {
        return Err(AppError::unauthorized("身份验证失败,请重新获取身份~"));
    }

    if !db::clan_exists_active(&state.pool, &tag).await? {
        return Err(AppError::unauthorized("部落异常~"));
    }

    let round = db::round_latest(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("暂无轮次"))?;
    let remaining = (round.starts_at - now_cn()).num_seconds() as f64;

    Ok(Json(js!({
        "code": true,
        "msg": "Ok",
        "data": { "time": remaining }
    })))
}

#[allow(dead_code)]
fn approx_now_secs() -> f64 {
    now_secs()
}
