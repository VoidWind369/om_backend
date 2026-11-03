//! 后台权限校验。对应旧 `common.ValidatePower`。

use crate::db;
use crate::error::{AppError, AppResult};
use crate::models::{AdminRow, Clan, Permission};
use crate::service::matchmaking::format_tag;
use crate::state::AppState;

/// 校验管理员权限；`tag` 存在时继续校验该部落是否属于管理员的联盟。
pub async fn validate_power(
    state: &AppState,
    openid: &str,
    permission: Permission,
    tag: Option<&str>,
) -> AppResult<(AdminRow, Option<Clan>)> {
    let admin = db::admin_has_permission(&state.pool, openid, permission.code())
        .await?
        .ok_or_else(|| AppError::biz("管理员权限不够"))?;

    let Some(tag) = tag else {
        return Ok((admin, None));
    };

    let formatted = format_tag(tag);
    let clan = db::clan_get(&state.pool, &formatted)
        .await?
        .ok_or_else(|| AppError::biz("部落不存在"))?;

    // 旧逻辑：N 盟（2）按 O 盟（0）比较；0/1/2/3/7 盟必须与本盟一致
    let mut comparable = clan.alliance;
    if comparable == 2 {
        comparable = 0;
    }
    if matches!(comparable, 0 | 1 | 2 | 3 | 7) && comparable != admin.alliance {
        return Err(AppError::biz("不是自己联盟的部落哦~"));
    }

    Ok((admin, Some(clan)))
}

pub async fn require_power(state: &AppState, openid: &str, permission: Permission) -> AppResult<AdminRow> {
    let (admin, _) = validate_power(state, openid, permission, None).await?;
    Ok(admin)
}

/// 旧代码里大量直接取管理员名用于日志
pub async fn admin_display_name(state: &AppState, openid: &str) -> Option<String> {
    db::admin_get_by_openid(&state.pool, openid)
        .await
        .ok()
        .flatten()
        .and_then(|admin| admin.display_name)
}
