//! 逆转券（旧 surewin）接口。

use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_msg, ok_ok};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{alliance_label, fmt_date_compact, Permission};
use crate::service::authz::{admin_display_name, validate_power};
use crate::service::matchmaking::format_tag;
use crate::service::view::clan_brief;
use crate::state::SharedState;

async fn ticket_json(state: &SharedState, ticket: &crate::models::ComebackTicket) -> AppResult<Value> {
    Ok(json!({
        "id": ticket.id,
        "create_time": fmt_date_compact(ticket.created_at),
        "tag": clan_brief(state, &ticket.clan_tag).await?,
        "time": ticket.round_id,
    }))
}

/// GET /sure/win/?tag=
pub async fn list_tickets(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = format_tag(&params.require_string("tag", "缺少标签")?);
    let tickets = db::ticket_list_by_clan(&state.pool, &tag, 10).await?;

    let mut data = Vec::with_capacity(tickets.len());
    for ticket in &tickets {
        data.push(ticket_json(&state, ticket).await?);
    }
    Ok(ok_ok(Value::Array(data)))
}

/// POST /sure/win/ 发放逆转券
pub async fn create_tickets(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("my_tag", "未查到该部落")?;
    let num = params.require_i64("num", "次数不能为空")?;
    if num <= 0 || num > 100 {
        return Err(AppError::biz("次数不正确"));
    }

    let (admin, clan) = validate_power(&state, &auth.openid, Permission::AddWorm, Some(&tag)).await?;
    let clan = clan.ok_or_else(|| AppError::biz("未查到该部落"))?;

    let mut last_id = 0i64;
    for _ in 0..num {
        last_id = db::ticket_create(&state.pool, &clan.tag).await?;
    }

    let content = format!("增加逆转券{num}次");
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin.display_name.as_deref()).await?;

    let ticket = db::ticket_get(&state.pool, last_id)
        .await?
        .ok_or_else(|| AppError::biz("发放失败"))?;
    Ok(ok(ticket_json(&state, &ticket).await?))
}

/// GET /sure/win/all 未使用的逆转券按部落聚合
pub async fn ticket_summary(State(state): State<SharedState>, _auth: AuthUser) -> AppResult<Json<Value>> {
    let rows = db::ticket_unused_summary(&state.pool).await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(tag, name, num, alliance)| {
            json!({
                "tag__tag": tag,
                "tag__name": name,
                "num": num,
                "tag__unionchoices": alliance,
                "tag__union": alliance_label(alliance),
            })
        })
        .collect();
    Ok(ok_ok(Value::Array(data)))
}

/// GET /sure/win/{pk}/ 删除单张逆转券
pub async fn delete_ticket(
    State(state): State<SharedState>,
    auth: AuthUser,
    Path(pk): Path<i64>,
) -> AppResult<Json<Value>> {
    let ticket = db::ticket_get(&state.pool, pk)
        .await?
        .ok_or_else(|| AppError::biz("该id不存在"))?;

    let (_admin, clan) = validate_power(
        &state,
        &auth.openid,
        Permission::AddWorm,
        Some(&ticket.clan_tag),
    )
    .await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let content = format!(
        "删除了[{}]的逆转券,添加日期[{}],使用日期[{}]",
        clan.tag,
        ticket
            .created_at
            .map(|value| value.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default(),
        ticket
            .round_id
            .map(|value| value.to_string())
            .unwrap_or_else(|| "待用".to_string())
    );
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_display_name(&state, &auth.openid).await.as_deref())
        .await?;

    db::ticket_delete(&state.pool, pk).await?;
    Ok(ok_msg("删除成功~"))
}
