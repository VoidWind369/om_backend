//! 管理员与权限接口。

use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};

use crate::api::{ok, ok_ok};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::extract::{AuthUser, Params};
use crate::models::{alliance_label, Permission};
use crate::service::authz::{require_power, validate_power};
use crate::state::SharedState;

/// GET /user/admin/power/
pub async fn list_permissions(
    State(state): State<SharedState>,
    _auth: AuthUser,
) -> AppResult<Json<Value>> {
    let rows: Vec<(i16, String)> = sqlx::query_as("SELECT id, name FROM permissions ORDER BY id")
        .fetch_all(&state.pool)
        .await?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, name)| json!({ "id": id, "name": name }))
        .collect();
    Ok(ok_ok(Value::Array(data)))
}

async fn admin_json(state: &SharedState, account_id: i64, name: Option<String>, alliance: i16) -> AppResult<Value> {
    let powers = db::admin_permission_ids(&state.pool, account_id).await?;
    Ok(json!({
        "openid": account_id,
        "name": name,
        "admin_power": powers,
        "union": alliance_label(alliance),
    }))
}

/// GET /user/admin/?unionchoices=0
pub async fn list_admins(
    State(state): State<SharedState>,
    _auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let alliance = params.i64("unionchoices").unwrap_or(0) as i16;
    let admins = db::admin_list_by_alliance(&state.pool, alliance).await?;

    let mut data = Vec::with_capacity(admins.len());
    for admin in admins {
        data.push(admin_json(&state, admin.account_id, admin.display_name, admin.alliance).await?);
    }
    Ok(ok_ok(Value::Array(data)))
}

/// PUT /user/admin/ 更新管理员（旧实现是删除后重建）
pub async fn update_admin(
    State(state): State<SharedState>,
    auth: AuthUser,
    params: Params,
) -> AppResult<Json<Value>> {
    let account_id = params.require_i64("id", "身份号不正确哦~")?;

    let me = db::account_get_by_openid(&state.pool, &auth.openid).await?;
    if me.as_ref().map(|item| item.id) == Some(account_id) {
        return Err(AppError::biz("不能自己修改权限"));
    }

    let (admin, _) = validate_power(&state, &auth.openid, Permission::AddAdmin, None).await?;
    let account = db::account_get_by_id(&state.pool, account_id)
        .await?
        .ok_or_else(|| AppError::biz("身份号不正确哦~"))?;
    // 账号存在但还不是管理员 = 新增场景。老项目 get_object 此时返回 None 不报错，
    // 管理员记录本来就不存在，不能当成「身份号不正确」。
    let target = db::admin_get_by_openid(&state.pool, &account.openid).await?;
    let target_alliance = target
        .as_ref()
        .map(|item| item.alliance)
        .unwrap_or(admin.alliance);

    if admin.alliance != target_alliance {
        return Err(AppError::biz("不是自己联盟的管理哦~"));
    }

    let name = params.string("name").unwrap_or_default();
    let mut power_ids = params.string("admin_power_ids").unwrap_or_else(|| "0".to_string());
    if auth.openid != state.config.admin_super_openid {
        // 普通管理员不能授予「添加时间」「发布 40 时间」两项。
        // 对齐老 AdminSerializer.create：只有写死的 ochvo...FPk 账号可放行，
        // 与 super_openid(hscoc) 是两个不同账号，不可合并。
        power_ids = power_ids.replace('4', "0").replace('8', "0");
    }

    db::admin_delete(&state.pool, account_id).await?;

    if power_ids == "0" || power_ids.is_empty() {
        // 删除管理 = 只解除权限（admins 记录 + 权限关联），绝不动 accounts 身份号。
        // 老项目此处不留日志，补一条留底：谁撤了谁的管理权限。
        let removed_name = target.as_ref().and_then(|item| item.display_name.clone());
        db::admin_log(
            &state.pool,
            "删除管理",
            removed_name.as_deref(),
            admin.display_name.as_deref(),
        )
        .await?;
        let data = admin_json(&state, account_id, Some(name), target_alliance).await?;
        return Ok(ok(data));
    }

    let ids: Vec<i16> = power_ids
        .split(',')
        .filter_map(|value| value.trim().parse::<i16>().ok())
        .filter(|value| *value > 0)
        .collect();

    if ids.is_empty() {
        return Err(AppError::biz("权限都不存在"));
    }

    let valid: Vec<i16> = sqlx::query_scalar("SELECT id FROM permissions WHERE id = ANY($1)")
        .bind(&ids)
        .fetch_all(&state.pool)
        .await?;
    if valid.is_empty() {
        return Err(AppError::biz("权限都不存在"));
    }

    db::admin_insert(&state.pool, account_id, Some(&name), admin.alliance).await?;
    db::admin_set_permissions(&state.pool, account_id, &valid).await?;
    db::admin_log(&state.pool, "管理账户处理", Some(&name), admin.display_name.as_deref()).await?;

    let data = admin_json(&state, account_id, Some(name), admin.alliance).await?;
    Ok(ok(data))
}

/// 供其他模块复用的权限名
#[allow(dead_code)]
pub fn permission_name(permission: Permission) -> &'static str {
    permission.name()
}

/// 确保至少有一个管理员存在（首次部署引导）
#[allow(dead_code)]
pub async fn bootstrap_admin(state: &SharedState, openid: &str) -> AppResult<()> {
    let _ = require_power(state, openid, Permission::AddAdmin).await;
    Ok(())
}
