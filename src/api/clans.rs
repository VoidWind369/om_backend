//! 部落（clan）相关接口。

use std::collections::HashMap;

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_ok};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{
    alliance_label, clan_status_label, fmt_date, now_cn, Clan, Permission,
};
use crate::service::alliance::judge_tag_all_state;
use crate::service::authz::{admin_display_name, validate_power};
use crate::service::matchmaking::{format_tag, tag_is_valid};
use crate::state::SharedState;

struct ContactEntry {
    account_id: i64,
    nickname: Option<String>,
    qqs: Vec<String>,
}

fn contact_json(entry: &ContactEntry) -> Value {
    json!({
        "name": entry.nickname,
        "id": entry.account_id,
        "qq_set": entry.qqs.iter().map(|qq| json!({ "qq": qq })).collect::<Vec<_>>(),
    })
}

fn clan_json(clan: &Clan, contacts: &[ContactEntry]) -> Value {
    json!({
        "tag": clan.tag,
        "name": clan.name,
        "score": clan.score,
        "partner_score": clan.partner_score,
        "create_time": fmt_date(clan.created_at),
        "modify_time": fmt_date(clan.updated_at),
        "union": alliance_label(clan.alliance),
        "state": clan_status_label(clan.status),
        "openid_set": contacts.iter().map(contact_json).collect::<Vec<_>>(),
    })
}

/// 批量取联络员，避免列表接口 N+1 查询
async fn contacts_map(state: &SharedState) -> AppResult<HashMap<String, Vec<ContactEntry>>> {
    let rows: Vec<(String, i64, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT ct.clan_tag, a.id, a.nickname, \
         (SELECT string_agg(q.qq, ',' ORDER BY q.qq) FROM qq_bindings q WHERE q.account_id = a.id) \
         FROM clan_contacts ct JOIN accounts a ON a.id = ct.account_id \
         ORDER BY ct.clan_tag, a.id",
    )
    .fetch_all(&state.pool)
    .await?;

    let mut map: HashMap<String, Vec<ContactEntry>> = HashMap::new();
    for (tag, account_id, nickname, qqs) in rows {
        let qqs = qqs
            .map(|raw| raw.split(',').filter(|v| !v.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        map.entry(tag)
            .or_default()
            .push(ContactEntry {
                account_id,
                nickname,
                qqs,
            });
    }
    Ok(map)
}

async fn contacts_for(state: &SharedState, tag: &str) -> AppResult<Vec<ContactEntry>> {
    let rows: Vec<(i64, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.nickname, \
         (SELECT string_agg(q.qq, ',' ORDER BY q.qq) FROM qq_bindings q WHERE q.account_id = a.id) \
         FROM clan_contacts ct JOIN accounts a ON a.id = ct.account_id \
         WHERE ct.clan_tag = $1 ORDER BY a.id",
    )
    .bind(tag)
    .fetch_all(&state.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(account_id, nickname, qqs)| ContactEntry {
            account_id,
            nickname,
            qqs: qqs
                .map(|raw| raw.split(',').filter(|v| !v.is_empty()).map(str::to_string).collect())
                .unwrap_or_default(),
        })
        .collect())
}

pub(crate) async fn clan_payload(state: &SharedState, clan: &Clan) -> AppResult<Value> {
    let contacts = contacts_for(state, &clan.tag).await?;
    Ok(clan_json(clan, &contacts))
}

/// GET /user/?tag=
pub async fn get_clan(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let check = judge_tag_all_state(&state, &tag).await?;

    let Some(clan) = check.clan else {
        if params.string_non_empty("statechoices").is_some() {
            return Err(AppError::biz("数据不存在"));
        }
        return Err(AppError::biz("数据不存在"));
    };

    Ok(ok_ok(clan_payload(&state, &clan).await?))
}

/// PUT /user/ 新增部落 / 把「未加盟」占位部落正式登记为联盟部落
///
/// 对齐老项目 `UserView`：get_object 在「部落不存在但传了 statechoices」时返回 None，
/// DRF 因 instance=None 走 serializer.create() 新建；新项目必须同样支持 INSERT 分支，
/// 否则机器人新增部落（tag 库里还没有）会被误判为「数据不存在」。
pub async fn update_clan(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    // 对齐老 UserSerializer.validate_tag：正则校验的是原始入参（format 前）。
    let raw_tag = params.require_string("tag", "缺少标签")?;
    if !tag_is_valid(&raw_tag) {
        return Err(AppError::biz("标签错误"));
    }
    let tag = format_tag(&raw_tag);
    let check = judge_tag_all_state(&state, &tag).await?;

    let name = params.require_string("name", "名字异常")?;
    let statechoices = params.require_i64("statechoices", "状态码错误")?;
    if !(0..=3).contains(&statechoices) {
        return Err(AppError::biz("状态码错误"));
    }
    let status = statechoices as i16;

    let permission = if status == 2 {
        Permission::AddWorm
    } else {
        Permission::AddClan
    };
    let (admin, _) = validate_power(&state, &auth.openid, permission, None).await?;

    let score = if admin.alliance == 0 { -4 } else { 0 };

    match check.clan {
        Some(clan) => {
            // 老 serializer.update()：非「未加盟」占位部落不允许覆盖。
            if clan.status != 3 {
                return Err(AppError::biz("部落已经存在"));
            }
            sqlx::query(
                "UPDATE clans SET name = $1, score = $2, partner_score = 0, alliance = $3, \
                 status = $4, created_at = $5, updated_at = $5 WHERE tag = $6",
            )
            .bind(&name)
            .bind(score)
            .bind(admin.alliance)
            .bind(status)
            .bind(now_cn())
            .bind(&tag)
            .execute(&state.pool)
            .await?;
        }
        None => {
            // 老 serializer.create()：部落不存在时新建（含首盟 -4 分）。
            // 与老项目 User(**validated_data).save() 对齐。
            db::clan_create(&state.pool, &tag, &name, admin.alliance, status, score).await?;
        }
    }

    db::admin_log(&state.pool, "添加部落", Some(&tag), admin.display_name.as_deref()).await?;

    let updated = db::clan_get(&state.pool, &tag)
        .await?
        .ok_or_else(|| AppError::biz("部落不存在"))?;
    Ok(ok(clan_payload(&state, &updated).await?))
}

/// GET /user/all/ 正常部落按积分升序（公开）
pub async fn list_clans(State(state): State<SharedState>) -> AppResult<Json<Value>> {
    let clans = db::clan_list_normal(&state.pool).await?;
    let mut contacts = contacts_map(&state).await?;
    let data: Vec<Value> = clans
        .iter()
        .map(|clan| {
            let items = contacts.remove(&clan.tag).unwrap_or_default();
            clan_json(clan, &items)
        })
        .collect();
    Ok(ok_ok(Value::Array(data)))
}

/// POST /user/update/state/
pub async fn update_clan_state(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::UpdateClanStatus, Some(&tag))
        .await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let new_status = params.require_i64("statechoices", "状态码相同或错误")?;
    if new_status == clan.status as i64 || !(0..=3).contains(&new_status) {
        return Err(AppError::biz("状态码相同或错误"));
    }
    let new_status = new_status as i16;

    if clan.status == 2 && db::record_has_worm_match_since(&state.pool, &clan.tag, 90).await? {
        return Err(AppError::biz("寄生虫近3个月有匹配记录"));
    }

    let content = format!(
        "修改账户状态【{}】→【{}】",
        clan_status_label(clan.status),
        clan_status_label(new_status)
    );
    let admin_name = admin_display_name(&state, &auth.openid).await;
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_name.as_deref()).await?;
    db::clan_set_status(&state.pool, &clan.tag, new_status).await?;

    Ok(ok(json!({
        "tag": clan.tag,
        "name": clan.name,
        "state": clan_status_label(new_status),
    })))
}

/// POST /user/update/name/
pub async fn update_clan_name(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::AddClan, Some(&tag)).await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let name = params.require_string("name", "名字异常")?;
    if name == clan.name {
        return Err(AppError::biz("名字异常"));
    }

    let content = format!("修改账户名字【{}】→【{}】", clan.name, name);
    let admin_name = admin_display_name(&state, &auth.openid).await;
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_name.as_deref()).await?;
    db::clan_set_name(&state.pool, &clan.tag, &name).await?;

    Ok(ok(json!({ "tag": clan.tag, "name": name })))
}

/// POST /user/add/openid/ 添加联络员
pub async fn add_contact(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::AddClan, Some(&tag)).await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let account_id = params.require_i64("id", "用户身份识别失败")?;
    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("用户身份识别失败"))?;

    db::clan_add_contact(&state.pool, account.id, &clan.tag).await?;

    let content = format!("添加了联络员{}", account.id);
    let admin_name = admin_display_name(&state, &auth.openid).await;
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_name.as_deref()).await?;

    Ok(ok(json!({ "tag": clan.tag, "id": account.id })))
}

/// DELETE /user/add/openid/ 解除联络员
pub async fn remove_contact(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = format_tag(&params.require_string("tag", "缺少标签")?);
    let account_id = params.require_i64("openid", "参数错误")?;

    let self_contact = db::clan_is_contact(&state.pool, &auth.openid, &tag).await?;
    let clan = if self_contact {
        db::clan_get(&state.pool, &tag).await?
    } else {
        validate_power(&state, &auth.openid, Permission::AddClan, Some(&tag))
            .await?
            .1
    };
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let exists: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM clan_contacts WHERE account_id = $1 AND clan_tag = $2 LIMIT 1",
    )
    .bind(account_id)
    .bind(&clan.tag)
    .fetch_optional(&state.pool)
    .await?;
    if exists.is_none() {
        return Err(AppError::biz("你部落没有这个联络员"));
    }

    db::clan_remove_contact(&state.pool, account_id, &clan.tag).await?;

    let content = format!("删除了联络员{account_id}");
    let admin_name = if self_contact {
        // 对齐老 UserAddOpenidView.delete：admin_name 记【当前登录联络员自己】的账号 id，
        // 而不是被删除的联络员 id（content 里才是被删除的那个）。
        let self_id = db::account_get_by_openid(&state.pool, &auth.openid)
            .await?
            .map(|item| item.id)
            .unwrap_or(account_id);
        Some(format!("联络员[{self_id}]"))
    } else {
        admin_display_name(&state, &auth.openid)
            .await
            .map(|name| format!("管理员{name}"))
    };
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_name.as_deref()).await?;

    Ok(ok(json!({ "tag": clan.tag, "openid": account_id })))
}

/// PUT /union/change/ 转移联盟并重算历史积分
pub async fn change_alliance(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let tag = params.require_string("tag", "缺少标签")?;
    let (_, clan) = validate_power(&state, &auth.openid, Permission::AddClan, Some(&tag)).await?;
    let clan = clan.ok_or_else(|| AppError::biz("部落不存在"))?;

    let alliance = params.require_i64("unionchoices", "数据不存在")? as i16;
    if alliance == clan.alliance {
        return Err(AppError::biz("联盟编号错误~"));
    }

    let records = db::record_list_for_clan(&state.pool, &clan.tag, false, false).await?;
    let mut init_score: i32 = 0;

    for record in records {
        if let Some(adjustment) = db::score_adjustment_get(&state.pool, record.id).await? {
            init_score -= adjustment.score;
        }
        if record.status != 4 {
            init_score -= record.result as i32;
            db::record_set_score_before(&state.pool, record.id, init_score).await?;
        }
    }

    sqlx::query("UPDATE clans SET score = 0, alliance = $1, updated_at = $2 WHERE tag = $3")
        .bind(alliance)
        .bind(now_cn())
        .bind(&clan.tag)
        .execute(&state.pool)
        .await?;

    let admin_name = admin_display_name(&state, &auth.openid).await;
    let content = format!(
        "{}部落转移至{}",
        admin_name.clone().unwrap_or_default(),
        alliance_label(alliance)
    );
    db::admin_log(&state.pool, &content, Some(&clan.tag), admin_name.as_deref()).await?;

    Ok(ok(json!({
        "tag": clan.tag,
        "union": alliance_label(alliance),
    })))
}
