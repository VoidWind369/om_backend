//! 杂项接口：健康检查、APK 版本、标签状态、积分重算。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_msg};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{alliance_label, now_cn, Permission};
use crate::service::alliance::judge_tag_all_state;
use crate::service::authz::{require_power, validate_power};
use crate::service::matchmaking::{format_tag, normalize_for_lookup};
use crate::state::SharedState;

/// GET /health
pub async fn health(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let round = db::round_latest(&state.pool).await?;
    Ok(Json(json!({
        "code": true,
        "msg": "Ok",
        "data": {
            "service": "om_backend",
            "version": env!("CARGO_PKG_VERSION"),
            "current_round": round.map(|item| item.id),
        }
    })))
}

/// GET /apk/num/
pub async fn apk_num(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let Some((num, url)) = db::apk_latest(&state.pool).await? else {
        return Err(AppError::biz("暂无版本信息"));
    };
    Ok(ok(json!({ "num": num, "url": url })))
}

/// GET /tag/{tag}/ 公开查询部落状态
pub async fn tag_state(
    State(state): State<SharedState>,
    axum::extract::Path(tag): axum::extract::Path<String>,
) -> AppResult<Json<Value>> {
    let check = judge_tag_all_state(&state, &tag).await?;
    Ok(Json(json!({
        "code": check.ok,
        "msg": check.msg,
        "data": check.data,
    })))
}

/// GET /init/mysql/ 旧预留接口
pub async fn init_placeholder() -> Json<Value> {
    Json(json!({ "code": true, "msg": "预留接口~", "data": null }))
}

/// POST /init/mysql/ 重算某部落积分链路
pub async fn init_score(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = format_tag(&params.require_string("tag", "缺少标签")?);
    let Some(clan) = db::clan_get(&state.pool, &tag).await? else {
        return Ok(ok_msg("更新成功~"));
    };

    let records = db::record_list_for_clan_asc(&state.pool, &tag).await?;
    let mut init_score: i32 = 1000;
    let mut init_partner_score: i32 = 0;

    for record in records {
        if record.status == 4 {
            db::record_set_score_before(&state.pool, record.id, init_partner_score).await?;
            init_partner_score += record.result as i32;
        } else {
            if init_score == 1000 {
                init_score = record.score_before;
            }
            db::record_set_score_before(&state.pool, record.id, init_score).await?;
            init_score += record.result as i32;
        }
        if let Some(adjustment) = db::score_adjustment_get(&state.pool, record.id).await? {
            init_score += adjustment.score;
        }
    }

    sqlx::query("UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4")
        .bind(init_score)
        .bind(init_partner_score)
        .bind(now_cn())
        .bind(&clan.tag)
        .execute(&state.pool)
        .await?;

    Ok(ok_msg("更新成功~"))
}

/// PUT /all/score/update/ 按联盟批量调整低于临界分的部落
pub async fn bulk_score_update(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let update_score = params.require_i64("update_score", "积分变动不能为空")? as i32;
    let max_score = params.require_i64("max_score", "临界分数不能为空")? as i32;

    let (admin, _) = validate_power(&state, &auth.openid, Permission::AddAdmin, None).await?;

    let clans: Vec<(String, i32)> = sqlx::query_as(
        "SELECT tag, score FROM clans WHERE alliance = $1 AND score < $2 ORDER BY score ASC",
    )
    .bind(admin.alliance)
    .bind(max_score)
    .fetch_all(&state.pool)
    .await?;

    for (tag, score) in clans {
        if !db::record_exists_non_partner(&state.pool, &tag).await? {
            continue;
        }
        sqlx::query("UPDATE clans SET score = $1, updated_at = $2 WHERE tag = $3")
            .bind(score + update_score)
            .bind(now_cn())
            .bind(&tag)
            .execute(&state.pool)
            .await?;
        sqlx::query(
            "UPDATE battle_records SET score_before = score_before + $1 \
             WHERE clan_tag = $2 AND status <> 4",
        )
        .bind(update_score)
        .bind(&tag)
        .execute(&state.pool)
        .await?;
    }

    Ok(ok(json!({ "union": alliance_label(admin.alliance) })))
}

/// 供调试：返回归一化后的标签
#[allow(dead_code)]
pub async fn normalized(tag: &str) -> String {
    normalize_for_lookup(tag)
}

/// 确保超管权限（仅启动引导用）
#[allow(dead_code)]
pub async fn ensure_super(state: &SharedState, openid: &str) -> AppResult<()> {
    let _ = require_power(state, openid, Permission::AddAdmin).await;
    Ok(())
}
