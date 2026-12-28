//! 登记、记录查询、积分修正等核心接口。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_msg, ok_ok};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{
    alliance_label, fmt_iso, method_label, now_cn, record_status_label, result_label, Permission,
};
use crate::service::authz::{admin_display_name, validate_power};
use crate::service::matchmaking::{format_tag, tag_is_valid};
use crate::service::registry::register;
use crate::service::view::{clan_brief, record_view, record_views, RecordViewOptions};
use crate::state::SharedState;

/// POST /record/ 登记
pub async fn create_record(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let my_tag = params.require_string("tag", "我方标签不符合规范")?;
    // 对齐老 RecoreSerializer.validate_tag：正则校验的是原始入参（format 前）。
    if !tag_is_valid(&my_tag) {
        return Err(AppError::biz("我方标签不符合规范"));
    }
    let opponent_tag = params.string_non_empty("opponent_tag");
    let data = register(&state, &auth.openid, &my_tag, opponent_tag).await?;
    Ok(ok(data))
}

/// GET /record/?tag=&type=
pub async fn list_records(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    Ok(ok_ok(Value::Array(
        list_record_views(&state, &params).await?,
    )))
}

/// 记录筛选 + 视图渲染：`/record` 与机器人专用的 `/bot/record` 共用同一份逻辑，
/// 两条通道的数据口径永远一致。
pub(crate) async fn list_record_views(
    state: &SharedState,
    params: &Params,
) -> AppResult<Vec<Value>> {
    let tag = format_tag(&params.require_string("tag", "缺少标签")?);
    // 库里 clan_tag 统一带 # 前缀；调用方带不带 # 都兼容（机器人传的是用户原始输入）
    let tag = format!("#{}", tag.trim_start_matches('#'));

    let raw_type = params.string("type").unwrap_or_default();
    let effective = if raw_type.is_empty() {
        "0".to_string()
    } else {
        raw_type
    };

    let records = if effective == "2" {
        db::record_list_by_clan_status(&state.pool, &tag, &[4]).await?
    } else if effective == "0" {
        db::record_list_for_clan(&state.pool, &tag, false, false).await?
    } else {
        db::record_list_for_clan(&state.pool, &tag, false, true).await?
    };

    record_views(state, &records).await
}

/// POST /record/delete/ 删除当前轮登记并回滚积分
pub async fn delete_record(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (admin, clan) = validate_power(&state, &auth.openid, Permission::DeleteRecord, Some(&tag))
        .await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let round = db::round_current_open(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("数据库为空"))?;

    let records = db::record_list_by_pairs(&state.pool, &clan.tag, round.id).await?;
    if records.is_empty() {
        return Err(AppError::biz("数据库为空"));
    }

    let first = &records[0];
    let my_tag = first.clan_tag.clone().unwrap_or_default();
    let opponent_tag = first.opponent_tag.clone().unwrap_or_default();

    // 旧库 scorechange 对记录是 PROTECT 关系，直接删除会抛 500。
    // 这里改成明确提示，避免积分修正被静默丢弃导致账目漂移。
    for record in &records {
        if db::score_adjustment_get(&state.pool, record.id).await?.is_some() {
            return Err(AppError::biz("该轮存在积分修正，请先撤销积分修正后再删除"));
        }
    }

    let Some(mut my_clan) = db::clan_get(&state.pool, &my_tag).await? else {
        return Err(AppError::biz("部落不存在"));
    };
    let Some(mut opponent_clan) = db::clan_get(&state.pool, &opponent_tag).await? else {
        return Err(AppError::biz("部落不存在"));
    };

    let mut tx = state.pool.begin().await?;

    if first.status == 0 || first.status == 4 {
        if first.status == 0 {
            sqlx::query(
                "UPDATE comeback_tickets SET round_id = NULL \
                 WHERE clan_tag = ANY($1) AND round_id = $2",
            )
            .bind(vec![my_tag.clone(), opponent_tag.clone()])
            .bind(round.id)
            .execute(&mut *tx)
            .await?;

            my_clan.score -= first.result as i32;
            opponent_clan.score += first.result as i32;
        } else {
            my_clan.partner_score -= first.result as i32;
            opponent_clan.partner_score += first.result as i32;
        }
        sqlx::query("UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4")
            .bind(my_clan.score)
            .bind(my_clan.partner_score)
            .bind(now_cn())
            .bind(&my_clan.tag)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4")
            .bind(opponent_clan.score)
            .bind(opponent_clan.partner_score)
            .bind(now_cn())
            .bind(&opponent_clan.tag)
            .execute(&mut *tx)
            .await?;
    }

    let content = format!("删除对战日记,{}VS{}", my_clan.tag, opponent_clan.tag);
    sqlx::query(
        "INSERT INTO admin_logs (content, subject, admin_name, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(content)
    .bind(&clan.tag)
    .bind(admin.display_name.clone())
    .bind(now_cn())
    .execute(&mut *tx)
    .await?;

    sqlx::query("DELETE FROM battle_records WHERE round_id = $1 AND (clan_tag = $2 OR opponent_tag = $2)")
        .bind(round.id)
        .bind(&clan.tag)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;

    Ok(ok_msg("修改成功~"))
}

/// DELETE /record/ 对外解除登记：鉴权与登记完全一致（联络员或 super）。
///
/// 与管理员专用的 POST /record/delete 并行存在：同一资源路径 `/record`，
/// 用 POST 创建 / DELETE 解除区分动作。两者鉴权不同、互不干扰，老接口不改一字。
/// 副作用逐条照抄 delete_record（同一事务），只把操作人标识换成当前联络员。
pub async fn delete_record_open(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    // 对齐登记 create_record：正则校验的是原始入参（format 前）。
    let raw_tag = params.require_string("tag", "我方标签不符合规范")?;
    if !tag_is_valid(&raw_tag) {
        return Err(AppError::biz("我方标签不符合规范"));
    }
    let tag = format_tag(&raw_tag);
    let clan = db::clan_get(&state.pool, &tag)
        .await?
        .ok_or_else(|| AppError::biz("部落不存在"))?;

    // 与登记 registry.rs 的联络员鉴权逐字同构：不查 admins、不调 validate_power。
    let is_super = auth.openid == state.config.super_openid;
    let is_contact = db::clan_is_contact(&state.pool, &auth.openid, &clan.tag).await?;
    if (!is_contact && !is_super) || (is_super && clan.alliance < 4) {
        return Err(AppError::biz("你不是该部落联络员~"));
    }

    // 以下副作用与 delete_record 完全相同（同一事务内提交）。
    let round = db::round_current_open(&state.pool)
        .await?
        .ok_or_else(|| AppError::biz("数据库为空"))?;

    let records = db::record_list_by_pairs(&state.pool, &clan.tag, round.id).await?;
    if records.is_empty() {
        return Err(AppError::biz("数据库为空"));
    }

    let first = &records[0];
    let my_tag = first.clan_tag.clone().unwrap_or_default();
    let opponent_tag = first.opponent_tag.clone().unwrap_or_default();

    // 旧库 scorechange 对记录是 PROTECT 关系，有修正先拒绝，避免账目漂移。
    for record in &records {
        if db::score_adjustment_get(&state.pool, record.id)
            .await?
            .is_some()
        {
            return Err(AppError::biz("该轮存在积分修正，请先撤销积分修正后再删除"));
        }
    }

    let Some(mut my_clan) = db::clan_get(&state.pool, &my_tag).await? else {
        return Err(AppError::biz("部落不存在"));
    };
    let Some(mut opponent_clan) = db::clan_get(&state.pool, &opponent_tag).await? else {
        return Err(AppError::biz("部落不存在"));
    };

    let mut tx = state.pool.begin().await?;

    if first.status == 0 || first.status == 4 {
        if first.status == 0 {
            sqlx::query(
                "UPDATE comeback_tickets SET round_id = NULL \
                 WHERE clan_tag = ANY($1) AND round_id = $2",
            )
            .bind(vec![my_tag.clone(), opponent_tag.clone()])
            .bind(round.id)
            .execute(&mut *tx)
            .await?;

            my_clan.score -= first.result as i32;
            opponent_clan.score += first.result as i32;
        } else {
            my_clan.partner_score -= first.result as i32;
            opponent_clan.partner_score += first.result as i32;
        }
        sqlx::query(
            "UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4",
        )
        .bind(my_clan.score)
        .bind(my_clan.partner_score)
        .bind(now_cn())
        .bind(&my_clan.tag)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4",
        )
        .bind(opponent_clan.score)
        .bind(opponent_clan.partner_score)
        .bind(now_cn())
        .bind(&opponent_clan.tag)
        .execute(&mut *tx)
        .await?;
    }

    // 联络员在 admins 表无记录，admin_name 用其 openid（如实的操作人标识）；
    // content 标注「对外解除」与管理员通道区分来源，便于审计。
    let content = format!("对外解除对战日记,{}VS{}", my_clan.tag, opponent_clan.tag);
    sqlx::query(
        "INSERT INTO admin_logs (content, subject, admin_name, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(content)
    .bind(&clan.tag)
    .bind(Some(auth.openid.clone()))
    .bind(now_cn())
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "DELETE FROM battle_records WHERE round_id = $1 AND (clan_tag = $2 OR opponent_tag = $2)",
    )
    .bind(round.id)
    .bind(&clan.tag)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ok_msg("修改成功~"))
}

/// POST /record/opposite/ 逆转输赢
pub async fn reverse_result(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::UpdateScore, Some(&tag)).await?;
    let Some(mut clan) = clan else {
        return Err(AppError::biz("部落不存在"));
    };

    // 逆转轮次按具体轮次号定位，不限制轮次新旧；逆转输赢按 0..=2 偏移定位。
    let round = if params.string_non_empty("round_id").is_some() {
        let round_id = params.require_i64("round_id", "轮次号不正确")?;
        let round = db::round_get(&state.pool, round_id)
            .await?
            .ok_or_else(|| AppError::biz(format!("轮次 {round_id} 不存在")))?;
        if !round.is_open {
            return Err(AppError::biz(format!("轮次 {round_id} 未开启")));
        }
        round
    } else {
        let offset = params.require_i64("time_offset", "偏移轮数不正确")?;
        if !(0..=2).contains(&offset) {
            return Err(AppError::biz("偏移轮数不正确"));
        }
        db::round_open_offset(&state.pool, offset)
            .await?
            .ok_or_else(|| AppError::biz("未查到正常匹配记录"))?
    };

    let record = db::record_get(&state.pool, &clan.tag, round.id)
        .await?
        .ok_or_else(|| AppError::biz("未查到正常匹配记录"))?;
    if record.is_reversed {
        return Err(AppError::biz("该记录已逆转"));
    }
    if record.result == 0 {
        return Err(AppError::biz("未查到正常匹配记录"));
    }
    if record.result != 1 && record.result != -1 {
        return Err(AppError::biz("该记录不能逆转"));
    }

    let opponent_tag = record.opponent_tag.clone().unwrap_or_default();
    let Some(mut opponent) = db::clan_get(&state.pool, &opponent_tag).await? else {
        return Err(AppError::biz("部落不存在"));
    };

    let delta = record.result as i32 * 2;
    if record.status == 0 {
        clan.score -= delta;
        opponent.score += delta;
    } else {
        clan.partner_score -= delta;
        opponent.partner_score += delta;
    }

    let mut tx = state.pool.begin().await?;

    sqlx::query("UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4")
        .bind(clan.score)
        .bind(clan.partner_score)
        .bind(now_cn())
        .bind(&clan.tag)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE clans SET score = $1, partner_score = $2, updated_at = $3 WHERE tag = $4")
        .bind(opponent.score)
        .bind(opponent.partner_score)
        .bind(now_cn())
        .bind(&opponent.tag)
        .execute(&mut *tx)
        .await?;

    // 镜像记录同步结果
    sqlx::query(
        "UPDATE battle_records SET result = $1, is_reversed = TRUE \
         WHERE clan_tag = $2 AND round_id = $3",
    )
    .bind(record.result)
    .bind(&opponent.tag)
    .bind(round.id)
    .execute(&mut *tx)
    .await?;

    let partner = record.status != 0;
    let operator = if partner { "=" } else { "<>" };
    let my_sql = format!(
        "UPDATE battle_records SET score_before = score_before - $1 \
         WHERE clan_tag = $2 AND round_id > $3 AND status {operator} 4"
    );
    let opponent_sql = format!(
        "UPDATE battle_records SET score_before = score_before + $1 \
         WHERE clan_tag = $2 AND round_id > $3 AND status {operator} 4"
    );
    sqlx::query(&my_sql)
        .bind(delta)
        .bind(&clan.tag)
        .bind(round.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(&opponent_sql)
        .bind(delta)
        .bind(&opponent.tag)
        .bind(round.id)
        .execute(&mut *tx)
        .await?;

    sqlx::query("UPDATE battle_records SET result = $1, is_reversed = TRUE WHERE id = $2")
        .bind(-record.result)
        .bind(record.id)
        .execute(&mut *tx)
        .await?;

    let admin_name = admin_display_name(&state, &auth.openid).await;
    for subject in [clan.tag.clone(), opponent.tag.clone()] {
        sqlx::query(
            "INSERT INTO admin_logs (content, subject, admin_name, created_at) VALUES ($1, $2, $3, $4)",
        )
        .bind("操作逆转输赢")
        .bind(subject)
        .bind(admin_name.clone())
        .bind(now_cn())
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;

    Ok(ok_msg("修改成功~"))
}

/// GET /record/now/time/ 当前轮全部登记
pub async fn list_current_round(
    State(state): State<SharedState>,
    _auth: AuthUser,
) -> AppResult<Json<Value>> {
    let Some(round) = db::round_current_open(&state.pool).await? else {
        return Ok(ok_ok(Value::Array(vec![])));
    };

    let records = db::record_list_for_round(&state.pool, round.id).await?;
    let mut data = Vec::with_capacity(records.len());
    for record in &records {
        let my_clan = match record.clan_tag.as_deref() {
            Some(tag) => match db::clan_get(&state.pool, tag).await? {
                Some(clan) => json!({
                    "name": clan.name,
                    "union": alliance_label(clan.alliance),
                }),
                None => json!({ "name": "", "union": "" }),
            },
            None => json!({ "name": "", "union": "" }),
        };

        data.push(json!({
            "result": result_label(record.result),
            "is_reversed": record.is_reversed,
            "state": record_status_label(record.status),
            "tag": record.clan_tag,
            "opponent_clan": match record.opponent_tag.as_deref() {
                Some(tag) => clan_brief(&state, tag).await?,
                None => Value::Null,
            },
            "time_id": record.round_id,
            "my_clan": my_clan,
        }));
    }

    Ok(ok_ok(Value::Array(data)))
}

/// GET /openid/record/ 我绑定的正常部落当前轮登记
pub async fn list_my_records(
    State(state): State<SharedState>,
    auth: AuthUser,
) -> AppResult<Json<Value>> {
    let Some(round) = db::round_current_open(&state.pool).await? else {
        return Ok(ok_ok(Value::Array(vec![])));
    };

    let clans = db::clan_list_by_account(&state.pool, &auth.openid).await?;
    let tags: Vec<String> = clans
        .into_iter()
        .filter(|clan| clan.status == 0)
        .map(|clan| clan.tag)
        .collect();

    if tags.is_empty() {
        return Ok(ok_ok(Value::Array(vec![])));
    }

    let records = db::record_list_for_tags_round(&state.pool, &tags, round.id).await?;
    Ok(ok_ok(Value::Array(record_views(&state, &records).await?)))
}

/// GET /find/record/?tag= 公开查询部落当前轮是否处于异常状态
pub async fn find_record(
    State(state): State<SharedState>,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let round = db::round_current_open(&state.pool).await?;

    let abnormal = match round {
        Some(round) => db::record_find_abnormal(&state.pool, &tag, round.id)
            .await?
            .is_some(),
        None => false,
    };

    Ok(ok(Value::Bool(!abnormal)))
}

/// GET /score/change/
pub async fn list_score_changes(
    State(state): State<SharedState>,
    _auth: AuthUser,
) -> AppResult<Json<Value>> {
    let items = db::score_adjustment_list(&state.pool, 10).await?;
    let mut data = Vec::with_capacity(items.len());
    for item in items {
        let record = db::record_get_by_id(&state.pool, item.record_id).await?;
        data.push(json!({
            "record": { "tag": record.and_then(|r| r.clan_tag) },
            "score": item.score,
            "create_time": fmt_iso(item.created_at),
        }));
    }
    Ok(ok_ok(Value::Array(data)))
}

/// POST /score/change/ 单条记录积分修正
pub async fn create_score_change(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::UpdateScore, Some(&tag)).await?;
    let Some(mut clan) = clan else {
        return Err(AppError::biz("部落不存在"));
    };

    let score = params.require_i64("score", "请填写合法的分数")? as i32;
    let offset = params.require_i64("time_offset", "偏移轮数不正确")?;
    if !(0..=2).contains(&offset) {
        return Err(AppError::biz("偏移轮数不正确"));
    }

    let round = db::round_open_offset(&state.pool, offset)
        .await?
        .ok_or_else(|| AppError::biz("数据无数据记录"))?;
    let record = db::record_get(&state.pool, &clan.tag, round.id)
        .await?
        .ok_or_else(|| AppError::biz("数据无数据记录"))?;
    // 对齐老 ScoreChangeSerializer.create：先查记录、再校验分数范围。
    if !(-4..=4).contains(&score) {
        return Err(AppError::biz("请填写合法的分数"));
    }

    let existing = db::score_adjustment_get(&state.pool, record.id).await?;
    if (existing.is_some() && score != 0) || (existing.is_none() && score == 0) {
        return Err(AppError::biz("请查看积分变动是否正确"));
    }
    if record.status != 2 && score < 0 && clan.alliance == 0 {
        return Err(AppError::biz("对手不是寄生虫"));
    }

    let delta = if score == 0 {
        -existing.as_ref().map(|item| item.score).unwrap_or(0)
    } else {
        score
    };

    let mut tx = state.pool.begin().await?;

    if score == 0 {
        sqlx::query("DELETE FROM score_adjustments WHERE record_id = $1")
            .bind(record.id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO score_adjustments (record_id, score, created_at) VALUES ($1, $2, $3)",
        )
        .bind(record.id)
        .bind(score)
        .bind(now_cn())
        .execute(&mut *tx)
        .await?;
    }

    clan.score += delta;
    sqlx::query("UPDATE clans SET score = $1, updated_at = $2 WHERE tag = $3")
        .bind(clan.score)
        .bind(now_cn())
        .bind(&clan.tag)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "UPDATE battle_records SET score_before = score_before + $1 \
         WHERE clan_tag = $2 AND round_id > $3 AND status <> 4",
    )
    .bind(delta)
    .bind(&clan.tag)
    .bind(round.id)
    .execute(&mut *tx)
    .await?;

    let content = format!("{}轮积分{}", round.id, score);
    let admin_name = admin_display_name(&state, &auth.openid).await;
    sqlx::query(
        "INSERT INTO admin_logs (content, subject, admin_name, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(content)
    .bind(&clan.tag)
    .bind(admin_name)
    .bind(now_cn())
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(ok(json!({
        "record": { "tag": clan.tag },
        "score": delta,
        "create_time": fmt_iso(Some(now_cn())),
    })))
}

/// 给记录视图补上我方部落名（列表场景不需要）
#[allow(dead_code)]
pub async fn _record_with_name(
    state: &SharedState,
    record: &crate::models::BattleRecord,
) -> AppResult<Value> {
    record_view(
        state,
        record,
        RecordViewOptions {
            my_clan_name: Some(String::new()),
            ..Default::default()
        },
    )
    .await
}

#[allow(dead_code)]
fn _unused(record: &crate::models::BattleRecord) -> (&'static str, &'static str) {
    (method_label(record.method), result_label(record.result))
}
