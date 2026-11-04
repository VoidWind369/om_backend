//! 身份解析与会话签发。
//!
//! 玩家身份由 QQ 机器人建立的账号体系承载（是否首次交互自动建号由
//! `AUTO_CREATE_ACCOUNT` 控制，默认关闭）；
//! Web 管理端测试阶段走 `/dev/token` 的身份直登。几条入口共用同一套「把用户
//! 输入的字符串变成账号」的逻辑，避免各写一份、行为漂移。
//!
//! 支持的输入形态：
//! - `#TAG`：取该部落最早绑定的联络员身份
//! - 纯数字：按账号 ID 查
//! - 其他：按 openid 精确匹配

use serde_json::{json, Value};

use crate::auth::create_token;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::models::Account;
use crate::service::matchmaking::format_tag;
use crate::state::SharedState;

/// 把手写输入解析成账号。
///
/// `create_if_missing` 为真时才允许把没查到的字符串当新 openid 落库。
/// 目前只有 `/dev/token` 身份直登会传 `true`；其余入口一律 `false`，
/// 用户打错一位数字应该看到「找不到该身份」，而不是在库里多出一条空账号。
pub async fn resolve_account(
    state: &SharedState,
    raw: &str,
    create_if_missing: bool,
) -> AppResult<Account> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("请输入身份号或部落标签".into()));
    }

    if trimmed.starts_with('#') || trimmed.starts_with('＃') || trimmed.starts_with('井') {
        let tag = format_tag(trimmed);
        let openid: Option<String> = sqlx::query_scalar(
            "SELECT a.openid FROM clan_contacts ct JOIN accounts a ON a.id = ct.account_id \
             WHERE ct.clan_tag = $1 ORDER BY a.id LIMIT 1",
        )
        .bind(&tag)
        .fetch_optional(&state.pool)
        .await?;

        let openid = openid.ok_or_else(|| AppError::biz(format!("部落 {tag} 暂无联络员")))?;
        return db::account_get_by_openid(&state.pool, &openid)
            .await?
            .ok_or_else(|| AppError::biz("数据不存在"));
    }

    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(id) = trimmed.parse::<i64>() {
            if let Some(account) = db::account_get_by_id(&state.pool, id).await? {
                return Ok(account);
            }
        }
    }

    // 非数字、非标签：先按既有 openid 查，命中就放行（老账号的 openid 也是合法的登录名）
    if let Some(account) = db::account_get_by_openid(&state.pool, trimmed).await? {
        return Ok(account);
    }

    if !create_if_missing {
        return Err(AppError::Validation(
            "找不到该身份：请填账号 ID 或 #部落标签".into(),
        ));
    }

    db::account_create(&state.pool, trimmed).await
}

/// 登录成功后返回给前端的会话体。
///
/// `admin_power` / `is_lock` 是 Web 端判断「显不显示某个按钮、某块导航」的依据；
/// 后端接口仍会独立校验权限，这里只是让界面少显示点了也白点的东西。
pub async fn build_session(state: &SharedState, account: &Account) -> AppResult<Value> {
    let permissions = match db::admin_get_by_openid(&state.pool, &account.openid).await? {
        Some(admin) => db::admin_permission_ids(&state.pool, admin.account_id).await?,
        None => Vec::new(),
    };
    let is_lock = db::account_has_normal_clan(&state.pool, &account.openid).await?;
    let token = create_token(&state.config, &account.openid)?;

    Ok(json!({
        "token": token,
        "openid": account.id,
        "name": account.nickname,
        "admin_power": permissions,
        "is_lock": is_lock,
    }))
}
