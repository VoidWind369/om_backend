//! 网站登录码（验证码）：生成与校验。
//!
//! 链路：玩家在 QQ 私聊机器人发送「登录」→ 这里为他的身份生成 6 位登录码
//! → 玩家在网站登录页填「身份号 + 登录码」→ 校验通过后才签发 token。
//!
//! 规则：
//! - 6 位，字母与数字混合，剔除 `I`/`L`/`O`/`0`/`1` 等手抄易混字符；
//! - 统一存大写，校验时把输入 `.trim().to_uppercase()`，因此**不区分大小写**；
//! - 有效期 5 分钟，一条码只能用一次；
//! - 同一身份生成新码时，之前未使用的码立即作废（同时只有一条可用）；
//! - 连续输错 5 次，该码作废，必须重新获取。

use rand::Rng;

use crate::error::{AppError, AppResult};
use crate::state::SharedState;

/// 登录码字符集：去掉 I、L、O、0、1，避免玩家手抄时分不清
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE_LEN: usize = 6;
/// 登录码有效期（分钟）
pub const TTL_MINUTES: i64 = 5;
/// 连续输错多少次作废
const MAX_ATTEMPTS: i16 = 5;

/// 现在（与库里其它表一致，按东八区存 naive timestamp）
const NOW: &str = "(now() AT TIME ZONE 'Asia/Shanghai')";

fn random_code() -> String {
    let mut rng = rand::thread_rng();
    (0..CODE_LEN)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect()
}

/// 为指定身份生成一条新登录码，返回 `(登录码, 有效期分钟数)`。
pub async fn issue(state: &SharedState, account_id: i64) -> AppResult<(String, i64)> {
    // 先确认身份存在：不存在的身份不发码，免得机器人回一个用不了的码
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_optional(&state.pool)
        .await?;
    if exists.is_none() {
        return Err(AppError::biz("数据不存在"));
    }

    let code = random_code();

    // 旧码立即作废：同一身份同时只留一条可用码，避免多条码并存被撞
    sqlx::query(&format!(
        "UPDATE login_codes SET used_at = {NOW} WHERE account_id = $1 AND used_at IS NULL"
    ))
    .bind(account_id)
    .execute(&state.pool)
    .await?;

    sqlx::query(&format!(
        "INSERT INTO login_codes (account_id, code, expires_at) \
         VALUES ($1, $2, {NOW} + interval '{TTL_MINUTES} minutes')"
    ))
    .bind(account_id)
    .bind(&code)
    .execute(&state.pool)
    .await?;

    Ok((code, TTL_MINUTES))
}

/// 校验登录码，通过则把该码标记为已使用（一条码只能用一次）。
pub async fn verify(state: &SharedState, account_id: i64, input: &str) -> AppResult<()> {
    // 不区分大小写：统一转大写后比较；顺手去掉用户从手机上带进来的空白
    let code = input.trim().to_uppercase();
    if code.is_empty() {
        return Err(AppError::biz("请输入登录码"));
    }

    // 取该身份最新一条「未使用且未过期」的码
    let row: Option<(i64, String, i16)> = sqlx::query_as(&format!(
        "SELECT id, code, failed_attempts FROM login_codes \
         WHERE account_id = $1 AND used_at IS NULL AND expires_at > {NOW} \
         ORDER BY id DESC LIMIT 1"
    ))
    .bind(account_id)
    .fetch_optional(&state.pool)
    .await?;

    let Some((id, expected, attempts)) = row else {
        return Err(AppError::biz(
            "登录码不正确或已过期，请私聊 QQ 机器人发送「登录」重新获取",
        ));
    };

    if code != expected {
        let attempts = attempts + 1;
        if attempts >= MAX_ATTEMPTS {
            sqlx::query(&format!(
                "UPDATE login_codes SET failed_attempts = $2, used_at = {NOW} WHERE id = $1"
            ))
            .bind(id)
            .bind(attempts)
            .execute(&state.pool)
            .await?;
            return Err(AppError::biz(
                "登录码输错次数过多，请私聊 QQ 机器人发送「登录」重新获取",
            ));
        }

        sqlx::query("UPDATE login_codes SET failed_attempts = $2 WHERE id = $1")
            .bind(id)
            .bind(attempts)
            .execute(&state.pool)
            .await?;
        return Err(AppError::biz("登录码不正确，请检查后重试"));
    }

    // 一条码只用一次：条件更新兜住并发重复提交
    let affected = sqlx::query(&format!(
        "UPDATE login_codes SET used_at = {NOW} WHERE id = $1 AND used_at IS NULL"
    ))
    .bind(id)
    .execute(&state.pool)
    .await?
    .rows_affected();
    if affected == 0 {
        return Err(AppError::biz("登录码已被使用，请重新获取"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{random_code, ALPHABET, CODE_LEN};

    #[test]
    fn code_is_six_chars_from_safe_alphabet() {
        for _ in 0..200 {
            let code = random_code();
            assert_eq!(code.chars().count(), CODE_LEN);
            assert!(code
                .bytes()
                .all(|b| ALPHABET.contains(&b) && !b.is_ascii_lowercase()));
            // 易混字符一个都不能出现
            for bad in ['I', 'L', 'O', '0', '1'] {
                assert!(!code.contains(bad), "登录码出现了易混字符 {bad}: {code}");
            }
        }
    }

    #[test]
    fn codes_differ_between_calls() {
        let set: std::collections::HashSet<String> =
            (0..50).map(|_| random_code()).collect();
        assert!(set.len() > 40, "随机性异常：50 次只生成 {} 个不同码", set.len());
    }
}
