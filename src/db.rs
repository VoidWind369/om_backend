//! 数据访问层。SQL 集中在此，业务层只处理规则。

use chrono::NaiveDateTime;
use sqlx::PgPool;

use crate::error::AppResult;
use crate::models::{
    now_cn, Account, AdminRow, BattleRecord, Clan, ComebackTicket, Round, ScoreAdjustment,
};

// ============================ 轮次 ============================

pub async fn round_latest(pool: &PgPool) -> AppResult<Option<Round>> {
    let row = sqlx::query_as::<_, Round>(
        "SELECT id, starts_at, published_at, is_open, judge_high_wins, created_at \
         FROM rounds ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn round_current_open(pool: &PgPool) -> AppResult<Option<Round>> {
    let row = sqlx::query_as::<_, Round>(
        "SELECT id, starts_at, published_at, is_open, judge_high_wins, created_at \
         FROM rounds WHERE is_open ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// 对应旧代码 `Time.objects.filter(lock=False)[offset]`
pub async fn round_open_offset(pool: &PgPool, offset: i64) -> AppResult<Option<Round>> {
    let row = sqlx::query_as::<_, Round>(
        "SELECT id, starts_at, published_at, is_open, judge_high_wins, created_at \
         FROM rounds WHERE is_open ORDER BY id DESC OFFSET $1 LIMIT 1",
    )
    .bind(offset)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn round_get(pool: &PgPool, id: i64) -> AppResult<Option<Round>> {
    let row = sqlx::query_as::<_, Round>(
        "SELECT id, starts_at, published_at, is_open, judge_high_wins, created_at \
         FROM rounds WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn round_insert(
    pool: &PgPool,
    id: i64,
    starts_at: NaiveDateTime,
    judge_high_wins: bool,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO rounds (id, starts_at, is_open, judge_high_wins, created_at) \
         VALUES ($1, $2, FALSE, $3, $4) \
         ON CONFLICT (id) DO UPDATE SET starts_at = EXCLUDED.starts_at, \
             judge_high_wins = EXCLUDED.judge_high_wins",
    )
    .bind(id)
    .bind(starts_at)
    .bind(judge_high_wins)
    .bind(now_cn())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn round_update_starts_at(pool: &PgPool, id: i64, starts_at: NaiveDateTime) -> AppResult<()> {
    sqlx::query("UPDATE rounds SET starts_at = $1 WHERE id = $2")
        .bind(starts_at)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn round_set_open(pool: &PgPool, id: i64, is_open: bool) -> AppResult<()> {
    sqlx::query("UPDATE rounds SET is_open = $1 WHERE id = $2")
        .bind(is_open)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn round_set_published(
    pool: &PgPool,
    id: i64,
    published_at: Option<NaiveDateTime>,
) -> AppResult<()> {
    sqlx::query("UPDATE rounds SET published_at = $1 WHERE id = $2")
        .bind(published_at)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// ============================ 部落 ============================

const CLAN_COLUMNS: &str = "tag, name, score, partner_score, alliance, status, created_at, updated_at";

pub async fn clan_get(pool: &PgPool, tag: &str) -> AppResult<Option<Clan>> {
    let sql = format!("SELECT {CLAN_COLUMNS} FROM clans WHERE tag = $1");
    let row = sqlx::query_as::<_, Clan>(&sql)
        .bind(tag)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn clan_create(
    pool: &PgPool,
    tag: &str,
    name: &str,
    alliance: i16,
    status: i16,
    score: i32,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO clans (tag, name, score, partner_score, alliance, status, created_at, updated_at) \
         VALUES ($1, $2, $3, 0, $4, $5, $6, $6) ON CONFLICT (tag) DO NOTHING",
    )
    .bind(tag)
    .bind(name)
    .bind(score)
    .bind(alliance)
    .bind(status)
    .bind(now_cn())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clan_save(pool: &PgPool, clan: &Clan) -> AppResult<()> {
    sqlx::query(
        "UPDATE clans SET name = $1, score = $2, partner_score = $3, alliance = $4, \
         status = $5, updated_at = $6 WHERE tag = $7",
    )
    .bind(&clan.name)
    .bind(clan.score)
    .bind(clan.partner_score)
    .bind(clan.alliance)
    .bind(clan.status)
    .bind(now_cn())
    .bind(&clan.tag)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clan_set_status(pool: &PgPool, tag: &str, status: i16) -> AppResult<()> {
    sqlx::query("UPDATE clans SET status = $1, updated_at = $2 WHERE tag = $3")
        .bind(status)
        .bind(now_cn())
        .bind(tag)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn clan_set_name(pool: &PgPool, tag: &str, name: &str) -> AppResult<()> {
    sqlx::query("UPDATE clans SET name = $1, updated_at = $2 WHERE tag = $3")
        .bind(name)
        .bind(now_cn())
        .bind(tag)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn clan_list_normal(pool: &PgPool) -> AppResult<Vec<Clan>> {
    let sql = format!(
        "SELECT {CLAN_COLUMNS} FROM clans WHERE status = 0 ORDER BY score ASC, tag ASC"
    );
    let rows = sqlx::query_as::<_, Clan>(&sql).fetch_all(pool).await?;
    Ok(rows)
}

/// 某身份绑定的部落
pub async fn clan_list_by_account(pool: &PgPool, openid: &str) -> AppResult<Vec<Clan>> {
    let sql = format!(
        "SELECT c.{cols} FROM clans c \
         JOIN clan_contacts ct ON ct.clan_tag = c.tag \
         JOIN accounts a ON a.id = ct.account_id \
         WHERE a.openid = $1",
        cols = CLAN_COLUMNS.replace(", ", ", c.")
    );
    let rows = sqlx::query_as::<_, Clan>(&sql)
        .bind(openid)
        .fetch_all(pool)
        .await?;
    Ok(rows)
}

pub async fn clan_is_contact(pool: &PgPool, openid: &str, tag: &str) -> AppResult<bool> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM clan_contacts ct JOIN accounts a ON a.id = ct.account_id \
         WHERE a.openid = $1 AND ct.clan_tag = $2 LIMIT 1",
    )
    .bind(openid)
    .bind(tag)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

pub async fn clan_add_contact(pool: &PgPool, account_id: i64, tag: &str) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO clan_contacts (account_id, clan_tag, created_at) VALUES ($1, $2, $3) \
         ON CONFLICT DO NOTHING",
    )
    .bind(account_id)
    .bind(tag)
    .bind(now_cn())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clan_remove_contact(pool: &PgPool, account_id: i64, tag: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM clan_contacts WHERE account_id = $1 AND clan_tag = $2")
        .bind(account_id)
        .bind(tag)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn clan_freeze_stale(pool: &PgPool, days: i64) -> AppResult<u64> {
    let affected = sqlx::query(
        "UPDATE clans SET status = 1, updated_at = $1 \
         WHERE status = 0 AND updated_at IS NOT NULL AND updated_at < $2",
    )
    .bind(now_cn())
    .bind(now_cn() - chrono::Duration::days(days))
    .execute(pool)
    .await?
    .rows_affected();
    Ok(affected)
}

pub async fn clan_exists_active(pool: &PgPool, tag: &str) -> AppResult<bool> {
    let found: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM clans WHERE tag = $1 AND status = 0 LIMIT 1")
            .bind(tag)
            .fetch_optional(pool)
            .await?;
    Ok(found.is_some())
}

// ============================ 对战记录 ============================

pub async fn record_get(pool: &PgPool, tag: &str, round_id: i64) -> AppResult<Option<BattleRecord>> {
    let row = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND round_id = $2",
    )
    .bind(tag)
    .bind(round_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn record_get_by_id(pool: &PgPool, id: i64) -> AppResult<Option<BattleRecord>> {
    let row = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// 最近一条指定结果/状态的记录的轮次号（旧代码里大量以 `time_id__gt` 做时间起点）
pub async fn record_latest_round_id(
    pool: &PgPool,
    tag: &str,
    result: i16,
    require_partner: Option<bool>,
) -> AppResult<i64> {
    let row: Option<Option<i64>> = match require_partner {
        Some(true) => {
            sqlx::query_scalar(
                "SELECT round_id FROM battle_records WHERE clan_tag = $1 AND result = $2 AND status = 4 \
                 ORDER BY round_id DESC NULLS LAST LIMIT 1",
            )
            .bind(tag)
            .bind(result)
            .fetch_optional(pool)
            .await?
        }
        Some(false) => {
            sqlx::query_scalar(
                "SELECT round_id FROM battle_records WHERE clan_tag = $1 AND result = $2 AND status <> 4 \
                 ORDER BY round_id DESC NULLS LAST LIMIT 1",
            )
            .bind(tag)
            .bind(result)
            .fetch_optional(pool)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "SELECT round_id FROM battle_records WHERE clan_tag = $1 AND result = $2 \
                 ORDER BY round_id DESC NULLS LAST LIMIT 1",
            )
            .bind(tag)
            .bind(result)
            .fetch_optional(pool)
            .await?
        }
    };
    Ok(row.flatten().unwrap_or(0))
}

pub async fn record_count_after(
    pool: &PgPool,
    tag: &str,
    result: i16,
    after_round: i64,
    normal_status_only: bool,
) -> AppResult<i64> {
    let sql = if normal_status_only {
        "SELECT count(*) FROM battle_records WHERE clan_tag = $1 AND result = $2 \
         AND round_id > $3 AND status = 0"
    } else {
        "SELECT count(*) FROM battle_records WHERE clan_tag = $1 AND result = $2 AND round_id > $3"
    };
    let count: i64 = sqlx::query_scalar(sql)
        .bind(tag)
        .bind(result)
        .bind(after_round)
        .fetch_one(pool)
        .await?;
    Ok(count)
}

pub async fn record_latest_before(
    pool: &PgPool,
    tag: &str,
    round_id: i64,
) -> AppResult<Option<BattleRecord>> {
    let row = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND round_id < $2 ORDER BY round_id DESC NULLS LAST LIMIT 1",
    )
    .bind(tag)
    .bind(round_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

#[allow(clippy::too_many_arguments)]
pub async fn record_insert(
    pool: &PgPool,
    clan_tag: &str,
    opponent_tag: &str,
    round_id: i64,
    score_before: i32,
    result: i16,
    status: i16,
    method: i16,
    is_bzlm_union: bool,
) -> AppResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO battle_records \
         (clan_tag, opponent_tag, round_id, score_before, result, status, method, is_bzlm_union, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(clan_tag)
    .bind(opponent_tag)
    .bind(round_id)
    .bind(score_before)
    .bind(result)
    .bind(status)
    .bind(method)
    .bind(is_bzlm_union)
    .bind(now_cn())
    .fetch_one(pool)
    .await?;
    Ok(id)
}

/// 删除一轮中与该部落相关的全部记录（旧代码的 Q(tag=x)|Q(opponent=x)）
pub async fn record_delete_related(pool: &PgPool, tag: &str, round_id: i64) -> AppResult<u64> {
    let affected = sqlx::query(
        "DELETE FROM battle_records WHERE round_id = $1 AND (clan_tag = $2 OR opponent_tag = $2)",
    )
    .bind(round_id)
    .bind(tag)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(affected)
}

pub async fn record_list_by_pairs(pool: &PgPool, tag: &str, round_id: i64) -> AppResult<Vec<BattleRecord>> {
    let rows = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE round_id = $1 AND (clan_tag = $2 OR opponent_tag = $2) ORDER BY id",
    )
    .bind(round_id)
    .bind(tag)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn record_set_result(pool: &PgPool, id: i64, result: i16) -> AppResult<()> {
    sqlx::query("UPDATE battle_records SET result = $1 WHERE id = $2")
        .bind(result)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn record_list_for_round(pool: &PgPool, round_id: i64) -> AppResult<Vec<BattleRecord>> {
    let rows = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records WHERE round_id = $1 ORDER BY id",
    )
    .bind(round_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn record_list_for_tags_round(
    pool: &PgPool,
    tags: &[String],
    round_id: i64,
) -> AppResult<Vec<BattleRecord>> {
    let rows = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE round_id = $1 AND clan_tag = ANY($2) ORDER BY id",
    )
    .bind(round_id)
    .bind(tags)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn record_list_for_clan(
    pool: &PgPool,
    tag: &str,
    only_partner: bool,
    exclude_partner: bool,
) -> AppResult<Vec<BattleRecord>> {
    let sql = if only_partner {
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND status = 4 ORDER BY round_id DESC NULLS LAST"
    } else if exclude_partner {
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND status <> 4 ORDER BY round_id DESC NULLS LAST"
    } else {
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records WHERE clan_tag = $1 ORDER BY round_id DESC NULLS LAST"
    };
    let rows = sqlx::query_as::<_, BattleRecord>(sql)
        .bind(tag)
        .fetch_all(pool)
        .await?;
    Ok(rows)
}

/// 重算积分用：按轮次从旧到新遍历
pub async fn record_list_for_clan_asc(pool: &PgPool, tag: &str) -> AppResult<Vec<BattleRecord>> {
    let rows = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records WHERE clan_tag = $1 ORDER BY round_id ASC",
    )
    .bind(tag)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn record_set_score_before(pool: &PgPool, id: i64, score: i32) -> AppResult<()> {
    sqlx::query("UPDATE battle_records SET score_before = $1 WHERE id = $2")
        .bind(score)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn record_shift_score_before(
    pool: &PgPool,
    tag: &str,
    after_round: i64,
    delta: i32,
    partner: bool,
) -> AppResult<u64> {
    let sql = if partner {
        "UPDATE battle_records SET score_before = score_before + $1 \
         WHERE clan_tag = $2 AND round_id > $3 AND status = 4"
    } else {
        "UPDATE battle_records SET score_before = score_before + $1 \
         WHERE clan_tag = $2 AND round_id > $3 AND status <> 4"
    };
    let affected = sqlx::query(sql)
        .bind(delta)
        .bind(tag)
        .bind(after_round)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(affected)
}

pub async fn record_shift_score_before_all(
    pool: &PgPool,
    tag: &str,
    delta: i32,
    partner: bool,
) -> AppResult<u64> {
    let sql = if partner {
        "UPDATE battle_records SET score_before = score_before + $1 WHERE clan_tag = $2 AND status = 4"
    } else {
        "UPDATE battle_records SET score_before = score_before + $1 WHERE clan_tag = $2 AND status <> 4"
    };
    let affected = sqlx::query(sql)
        .bind(delta)
        .bind(tag)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(affected)
}

pub async fn record_exists_non_partner(pool: &PgPool, tag: &str) -> AppResult<bool> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM battle_records WHERE clan_tag = $1 AND status <> 4 LIMIT 1",
    )
    .bind(tag)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

/// 近 N 天作为对手（寄生虫状态）匹配过
pub async fn record_has_worm_match_since(pool: &PgPool, tag: &str, days: i64) -> AppResult<bool> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM battle_records WHERE opponent_tag = $1 AND status = 2 AND created_at > $2 LIMIT 1",
    )
    .bind(tag)
    .bind(now_cn() - chrono::Duration::days(days))
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}

/// 指定轮次里，某部落处于 1/2/3 状态（用于公开查询接口）
pub async fn record_find_abnormal(
    pool: &PgPool,
    tag: &str,
    round_id: i64,
) -> AppResult<Option<BattleRecord>> {
    let row = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND round_id = $2 AND status IN (1, 2, 3) LIMIT 1",
    )
    .bind(tag)
    .bind(round_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn record_list_by_clan_status(
    pool: &PgPool,
    tag: &str,
    statuses: &[i16],
) -> AppResult<Vec<BattleRecord>> {
    let rows = sqlx::query_as::<_, BattleRecord>(
        "SELECT id, clan_tag, opponent_tag, round_id, score_before, result, status, method, \
         is_bzlm_union, reverse_count, created_at FROM battle_records \
         WHERE clan_tag = $1 AND status = ANY($2) ORDER BY round_id DESC NULLS LAST",
    )
    .bind(tag)
    .bind(statuses)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

// ============================ 积分修正 ============================

pub async fn score_adjustment_get(pool: &PgPool, record_id: i64) -> AppResult<Option<ScoreAdjustment>> {
    let row = sqlx::query_as::<_, ScoreAdjustment>(
        "SELECT record_id, score, created_at FROM score_adjustments WHERE record_id = $1",
    )
    .bind(record_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn score_adjustment_insert(pool: &PgPool, record_id: i64, score: i32) -> AppResult<()> {
    sqlx::query("INSERT INTO score_adjustments (record_id, score, created_at) VALUES ($1, $2, $3)")
        .bind(record_id)
        .bind(score)
        .bind(now_cn())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn score_adjustment_delete(pool: &PgPool, record_id: i64) -> AppResult<()> {
    sqlx::query("DELETE FROM score_adjustments WHERE record_id = $1")
        .bind(record_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn score_adjustment_list(pool: &PgPool, limit: i64) -> AppResult<Vec<ScoreAdjustment>> {
    let rows = sqlx::query_as::<_, ScoreAdjustment>(
        "SELECT record_id, score, created_at FROM score_adjustments ORDER BY record_id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

// ============================ 身份 / 管理员 ============================

pub async fn account_get_by_openid(pool: &PgPool, openid: &str) -> AppResult<Option<Account>> {
    let row = sqlx::query_as::<_, Account>(
        "SELECT id, openid, nickname FROM accounts WHERE openid = $1",
    )
    .bind(openid)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn account_get_by_id(pool: &PgPool, id: i64) -> AppResult<Option<Account>> {
    let row = sqlx::query_as::<_, Account>("SELECT id, openid, nickname FROM accounts WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn account_create(pool: &PgPool, openid: &str) -> AppResult<Account> {
    let row = sqlx::query_as::<_, Account>(
        "INSERT INTO accounts (openid, created_at) VALUES ($1, $2) \
         ON CONFLICT (openid) DO UPDATE SET openid = EXCLUDED.openid \
         RETURNING id, openid, nickname",
    )
    .bind(openid)
    .bind(now_cn())
    .fetch_one(pool)
    .await?;
    Ok(row)
}

pub async fn admin_get_by_openid(pool: &PgPool, openid: &str) -> AppResult<Option<AdminRow>> {
    let row = sqlx::query_as::<_, AdminRow>(
        "SELECT a.account_id, a.display_name, a.alliance FROM admins a \
         JOIN accounts acc ON acc.id = a.account_id WHERE acc.openid = $1",
    )
    .bind(openid)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn admin_permission_ids(pool: &PgPool, account_id: i64) -> AppResult<Vec<i16>> {
    let rows: Vec<i16> = sqlx::query_scalar(
        "SELECT permission_id FROM admin_permissions WHERE admin_id = $1 ORDER BY permission_id",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn admin_has_permission(
    pool: &PgPool,
    openid: &str,
    permission: i16,
) -> AppResult<Option<AdminRow>> {
    let row = sqlx::query_as::<_, AdminRow>(
        "SELECT a.account_id, a.display_name, a.alliance FROM admins a \
         JOIN accounts acc ON acc.id = a.account_id \
         JOIN admin_permissions p ON p.admin_id = a.account_id \
         WHERE acc.openid = $1 AND p.permission_id = $2 LIMIT 1",
    )
    .bind(openid)
    .bind(permission)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn admin_list_by_alliance(pool: &PgPool, alliance: i16) -> AppResult<Vec<AdminRow>> {
    let rows = sqlx::query_as::<_, AdminRow>(
        "SELECT account_id, display_name, alliance FROM admins \
         WHERE alliance = $1 ORDER BY alliance, account_id",
    )
    .bind(alliance)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn admin_insert(
    pool: &PgPool,
    account_id: i64,
    display_name: Option<&str>,
    alliance: i16,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO admins (account_id, display_name, alliance, created_at) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (account_id) DO UPDATE SET display_name = EXCLUDED.display_name, \
             alliance = EXCLUDED.alliance",
    )
    .bind(account_id)
    .bind(display_name)
    .bind(alliance)
    .bind(now_cn())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn admin_set_permissions(
    pool: &PgPool,
    account_id: i64,
    permission_ids: &[i16],
) -> AppResult<()> {
    sqlx::query("DELETE FROM admin_permissions WHERE admin_id = $1")
        .bind(account_id)
        .execute(pool)
        .await?;
    if permission_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO admin_permissions (admin_id, permission_id) \
         SELECT $1, unnest($2::smallint[]) ON CONFLICT DO NOTHING",
    )
    .bind(account_id)
    .bind(permission_ids)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn admin_delete(pool: &PgPool, account_id: i64) -> AppResult<()> {
    // 先清权限关联再删管理员记录。生产库 admin_permissions.admin_id 外键缺
    // ON DELETE CASCADE，直接删 admins 会被外键约束拒绝。这里显式清子表，
    // 与本地迁移定义的级联语义一致；只动 admins/admin_permissions，绝不动 accounts。
    sqlx::query("DELETE FROM admin_permissions WHERE admin_id = $1")
        .bind(account_id)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM admins WHERE account_id = $1")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn admin_log(pool: &PgPool, content: &str, subject: Option<&str>, admin_name: Option<&str>) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO admin_logs (content, subject, admin_name, created_at) VALUES ($1, $2, $3, $4)",
    )
    .bind(content)
    .bind(subject)
    .bind(admin_name)
    .bind(now_cn())
    .execute(pool)
    .await?;
    Ok(())
}

// ============================ 逆转券 ============================

pub async fn ticket_create(pool: &PgPool, clan_tag: &str) -> AppResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO comeback_tickets (clan_tag, created_at) VALUES ($1, $2) RETURNING id",
    )
    .bind(clan_tag)
    .bind(now_cn())
    .fetch_one(pool)
    .await?;
    Ok(id)
}

pub async fn ticket_get(pool: &PgPool, id: i64) -> AppResult<Option<ComebackTicket>> {
    let row = sqlx::query_as::<_, ComebackTicket>(
        "SELECT id, clan_tag, round_id, created_at FROM comeback_tickets WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn ticket_delete(pool: &PgPool, id: i64) -> AppResult<()> {
    sqlx::query("DELETE FROM comeback_tickets WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn ticket_list_by_clan(pool: &PgPool, clan_tag: &str, limit: i64) -> AppResult<Vec<ComebackTicket>> {
    let rows = sqlx::query_as::<_, ComebackTicket>(
        "SELECT id, clan_tag, round_id, created_at FROM comeback_tickets \
         WHERE clan_tag = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(clan_tag)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn ticket_unused_summary(pool: &PgPool) -> AppResult<Vec<(String, String, i64, i16)>> {
    let rows: Vec<(String, String, i64, i16)> = sqlx::query_as(
        "SELECT c.tag, c.name, count(t.id) AS num, c.alliance \
         FROM comeback_tickets t JOIN clans c ON c.tag = t.clan_tag \
         WHERE t.round_id IS NULL GROUP BY c.tag, c.name, c.alliance \
         ORDER BY num DESC, c.tag ASC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn ticket_release_for_round(pool: &PgPool, tags: &[String], round_id: i64) -> AppResult<()> {
    sqlx::query(
        "UPDATE comeback_tickets SET round_id = $1 WHERE clan_tag = ANY($2) AND round_id IS NULL",
    )
    .bind(round_id)
    .bind(tags)
    .execute(pool)
    .await?;
    Ok(())
}

// ============================ QQ / 其他 ============================

pub async fn qq_get(pool: &PgPool, qq: &str) -> AppResult<Option<(String, i64)>> {
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT qq, account_id FROM qq_bindings WHERE qq = $1")
            .bind(qq)
            .fetch_optional(pool)
            .await?;
    Ok(row)
}

pub async fn qq_bind(pool: &PgPool, qq: &str, account_id: i64) -> AppResult<()> {
    sqlx::query("INSERT INTO qq_bindings (qq, account_id, created_at) VALUES ($1, $2, $3)")
        .bind(qq)
        .bind(account_id)
        .bind(now_cn())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn round_view_log(pool: &PgPool, account_id: i64) -> AppResult<()> {
    sqlx::query("INSERT INTO round_views (account_id, created_at) VALUES ($1, $2)")
        .bind(account_id)
        .bind(now_cn())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn apk_latest(pool: &PgPool) -> AppResult<Option<(i32, String)>> {
    let row: Option<(i32, String)> = sqlx::query_as(
        "SELECT build_number, download_url FROM app_releases ORDER BY id ASC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// 某身份绑定了多少个正常部落
pub async fn account_has_normal_clan(pool: &PgPool, openid: &str) -> AppResult<bool> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM clan_contacts ct JOIN accounts a ON a.id = ct.account_id \
         JOIN clans c ON c.tag = ct.clan_tag \
         WHERE a.openid = $1 AND c.status = 0 LIMIT 1",
    )
    .bind(openid)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}
