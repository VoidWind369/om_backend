//! 登记模块核心流程。
//!
//! 严格对应旧 `app/record.py::RecoreSerializer.create` 的判定顺序：
//!   状态判定 → 已登记复用 → 联络员校验 → 对手占用校验 → 47 小时窗口
//!   → 对手状态判定 → 同盟保护 → 输赢计算 → 双条镜像落库 → 返回对手视图

use serde_json::Value;

use crate::db;
use crate::error::{AppError, AppResult};
use crate::models::{
    now_cn, record_status_label, BattleRecord, Clan, Round,
};
use crate::service::alliance::judge_tag_all_state;
use crate::service::matchmaking::{decide_by_tag, format_tag, tag_is_valid};
use crate::service::view::{record_view, RecordViewOptions};
use crate::state::AppState;

struct Outcome {
    result: i16,
    status: i16,
    method: i16,
    score_before: i32,
    opponent_score: i32,
    is_bzlm: bool,
}

/// 连输计数：(我方, 对方)
async fn lose_counts(state: &AppState, my: &Clan, opponent_tag: &str) -> AppResult<(i64, i64)> {
    let pool = &state.pool;
    let normal_only = !matches!(my.alliance, 0 | 2 | 3 | 4 | 6);
    let my_last_win = db::record_latest_round_id(pool, &my.tag, 1, None).await?;
    let opp_last_win = db::record_latest_round_id(pool, opponent_tag, 1, None).await?;
    let mine = db::record_count_after(pool, &my.tag, -1, my_last_win, normal_only).await?;
    let theirs = db::record_count_after(pool, opponent_tag, -1, opp_last_win, normal_only).await?;
    Ok((mine, theirs))
}

/// 连胜计数：(我方, 对方)
async fn win_counts(state: &AppState, my_tag: &str, opponent_tag: &str) -> AppResult<(i64, i64)> {
    let pool = &state.pool;
    let my_last_loss = db::record_latest_round_id(pool, my_tag, -1, None).await?;
    let opp_last_loss = db::record_latest_round_id(pool, opponent_tag, -1, None).await?;
    let mine = db::record_count_after(pool, my_tag, 1, my_last_loss, false).await?;
    let theirs = db::record_count_after(pool, opponent_tag, 1, opp_last_loss, false).await?;
    Ok((mine, theirs))
}

/// 最近一次「待判定」或「合作联盟」的轮次号
async fn win_time_ids(
    state: &AppState,
    my_tag: &str,
    opponent_tag: &str,
    partner: bool,
) -> AppResult<(i64, i64)> {
    let pool = &state.pool;
    let (result, require_partner) = if partner { (1, Some(true)) } else { (0, None) };
    let mine = db::record_latest_round_id(pool, my_tag, result, require_partner).await?;
    let theirs = db::record_latest_round_id(pool, opponent_tag, result, require_partner).await?;
    Ok((mine, theirs))
}

async fn self_outcome(
    state: &AppState,
    my: &Clan,
    opponent: &Clan,
    round: &Round,
) -> AppResult<Outcome> {
    let mut outcome = Outcome {
        result: 0,
        status: 0,
        method: 0,
        score_before: my.score,
        opponent_score: opponent.score,
        is_bzlm: false,
    };

    let (mine_loss, theirs_loss) = lose_counts(state, my, &opponent.tag).await?;
    let threshold = if my.alliance == 1 { 1 } else { 2 };
    if (mine_loss > threshold || theirs_loss > threshold) && mine_loss != theirs_loss {
        // 连输保护：连败更久的一方本轮判胜，用于打破连败。
        outcome.method = 3;
        outcome.result = if mine_loss > theirs_loss { 1 } else { -1 };
        return Ok(outcome);
    }

    if matches!(my.alliance, 0 | 2 | 3) {
        outcome.method = 1;

        let (mine_win, theirs_win) = win_counts(state, &my.tag, &opponent.tag).await?;
        if (mine_win > 4 || theirs_win > 4) && mine_win != theirs_win {
            outcome.result = if mine_win > theirs_win { -1 } else { 1 };
            return Ok(outcome);
        }

        if my.score != opponent.score {
            outcome.result = if my.score > opponent.score { -1 } else { 1 };
            return Ok(outcome);
        }

        let (mine_time, theirs_time) = win_time_ids(state, &my.tag, &opponent.tag, false).await?;
        if mine_time != theirs_time {
            outcome.result = if mine_time > theirs_time { -1 } else { 1 };
            return Ok(outcome);
        }
    }

    outcome.status = 0;
    outcome.method = 2;
    outcome.result = decide_by_tag(
        &my.tag,
        &opponent.tag,
        false,
        round.judge_high_wins,
        my.alliance,
    )?;
    Ok(outcome)
}

async fn partner_outcome(
    state: &AppState,
    my: &Clan,
    opponent: &Clan,
    round: &Round,
) -> AppResult<Outcome> {
    let mut outcome = Outcome {
        result: 0,
        status: 4,
        method: 1,
        score_before: my.partner_score,
        opponent_score: opponent.partner_score,
        is_bzlm: opponent.alliance == 4 || my.alliance == 4,
    };

    if my.partner_score != opponent.partner_score {
        outcome.result = if my.partner_score > opponent.partner_score {
            -1
        } else {
            1
        };
        return Ok(outcome);
    }

    let (mine_time, theirs_time) = win_time_ids(state, &my.tag, &opponent.tag, true).await?;
    if mine_time != theirs_time {
        outcome.result = if mine_time > theirs_time { -1 } else { 1 };
        return Ok(outcome);
    }

    outcome.status = 4;
    outcome.method = 2;
    outcome.result = decide_by_tag(
        &my.tag,
        &opponent.tag,
        true,
        round.judge_high_wins,
        my.alliance,
    )?;
    Ok(outcome)
}

async fn insert_record(
    conn: &mut sqlx::PgConnection,
    clan_tag: &str,
    opponent_tag: &str,
    round_id: i64,
    score_before: i32,
    result: i16,
    status: i16,
    method: i16,
    is_bzlm: bool,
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
    .bind(is_bzlm)
    .bind(now_cn())
    .fetch_one(conn)
    .await?;
    Ok(id)
}

async fn save_clan(conn: &mut sqlx::PgConnection, clan: &Clan) -> AppResult<()> {
    sqlx::query(
        "UPDATE clans SET score = $1, partner_score = $2, status = $3, updated_at = $4 WHERE tag = $5",
    )
    .bind(clan.score)
    .bind(clan.partner_score)
    .bind(clan.status)
    .bind(now_cn())
    .bind(&clan.tag)
    .execute(conn)
    .await?;
    Ok(())
}

/// 旧 `get_opponent_data`：附带对手最近状态、连输计数、我方部落名
async fn opponent_view(
    state: &AppState,
    record: &BattleRecord,
    my: &Clan,
    opponent_score: Option<i32>,
) -> AppResult<Value> {
    let pool = &state.pool;
    let opponent_tag = record.opponent_tag.clone().unwrap_or_default();
    let last_state = match db::record_latest_before(pool, &opponent_tag, record.round_id.unwrap_or(0))
        .await?
    {
        Some(item) => record_status_label(item.status).to_string(),
        None => "无记录".to_string(),
    };
    let (mine_loss, theirs_loss) = lose_counts(state, my, &opponent_tag).await?;
    let my_clan_name = match record.clan_tag.as_deref() {
        Some(tag) => db::clan_get(pool, tag).await?.map(|c| c.name).unwrap_or_default(),
        None => String::new(),
    };

    record_view(
        state,
        record,
        RecordViewOptions {
            opponent_score,
            opponent_last_state: Some(last_state),
            losenum: Some(vec![mine_loss, theirs_loss]),
            my_clan_name: Some(my_clan_name),
        },
    )
    .await
}

pub async fn register(
    state: &AppState,
    requester: &str,
    my_tag_input: &str,
    opponent_input: Option<String>,
) -> AppResult<Value> {
    let pool = &state.pool;

    let my_tag = format_tag(my_tag_input);
    let check = judge_tag_all_state(state, &my_tag).await?;
    if !check.ok {
        return Err(AppError::biz(format!("你的{}", check.msg)));
    }
    let mut my_user = check
        .clan
        .clone()
        .ok_or_else(|| AppError::biz("数据不存在"))?;

    let mut opponent_tag = opponent_input
        .as_deref()
        .map(format_tag)
        .filter(|value| !value.is_empty());

    if let Some(tag) = &opponent_tag {
        if !tag_is_valid(tag) {
            return Err(AppError::biz("标签错误"));
        }
        if tag == &my_tag {
            return Err(AppError::biz("标签重复"));
        }
    }

    let round = db::round_current_open(pool)
        .await?
        .ok_or_else(|| AppError::biz("下一轮未开启"))?;

    if let Some(record) = db::record_get(pool, &my_tag, round.id).await? {
        if let Some(tag) = &opponent_tag {
            if record.opponent_tag.as_deref() != Some(tag.as_str()) {
                return Err(AppError::biz(format!(
                    "你已被登记，请联系{}联络员解除登记",
                    record.opponent_tag.clone().unwrap_or_default()
                )));
            }
        }

        if record.status == 0 || record.status == 4 {
            let opponent = record.opponent_tag.clone().unwrap_or_default();
            let opponent_score = db::record_get(pool, &opponent, round.id)
                .await?
                .map(|item| item.score_before)
                .unwrap_or(0);
            return opponent_view(state, &record, &my_user, Some(opponent_score)).await;
        }

        let stored_opponent = record.opponent_tag.clone().unwrap_or_default();
        let opponent_check = judge_tag_all_state(state, &stored_opponent).await?;
        let opponent_status = opponent_check
            .clan
            .as_ref()
            .map(|item| item.status)
            .unwrap_or(3);

        if opponent_check.ok
            || ((record.status == 3 || record.status == 1) && opponent_status == 2)
        {
            opponent_tag = Some(stored_opponent);
            db::record_delete_related(pool, &my_tag, round.id).await?;
        } else {
            let name = match record.clan_tag.as_deref() {
                Some(tag) => db::clan_get(pool, tag).await?.map(|c| c.name).unwrap_or_default(),
                None => String::new(),
            };
            return record_view(
                state,
                &record,
                RecordViewOptions {
                    my_clan_name: Some(name),
                    ..Default::default()
                },
            )
            .await;
        }
    }

    let opponent_tag = opponent_tag.ok_or_else(|| AppError::biz("对手标签缺失"))?;

    let is_super = requester == state.config.super_openid;
    let is_contact = db::clan_is_contact(pool, requester, &my_tag).await?;
    if (!is_contact && !is_super) || (is_super && my_user.alliance < 4) {
        return Err(AppError::biz("你不是该部落联络员~"));
    }

    if let Some(other) = db::record_get(pool, &opponent_tag, round.id).await? {
        if other.opponent_tag.as_deref() != Some(my_tag.as_str()) {
            return Err(AppError::biz(format!(
                "对手{}已经和{}登记，请联系{}联络员解除登记",
                other.clan_tag.clone().unwrap_or_default(),
                other.opponent_tag.clone().unwrap_or_default(),
                other.clan_tag.clone().unwrap_or_default()
            )));
        }
        if other.status == 3 || other.status == 1 {
            db::record_delete_related(pool, &my_tag, round.id).await?;
        }
    }

    if (now_cn() - round.starts_at).num_seconds() > 60 * 60 * 47 {
        return Err(AppError::biz("下一轮未开启"));
    }

    let opponent_check = judge_tag_all_state(state, &opponent_tag).await?;
    if !opponent_check.ok && opponent_check.msg != "部落状态异常" {
        return Err(AppError::biz(opponent_check.msg));
    }

    let mut opponent_user = match opponent_check.clan.clone() {
        Some(clan) => clan,
        None => {
            db::clan_create(pool, &opponent_tag, "未知", 5, 3, 0).await?;
            db::clan_get(pool, &opponent_tag)
                .await?
                .ok_or_else(|| AppError::biz("对手部落创建失败"))?
        }
    };

    if my_user.alliance == opponent_user.alliance
        && (my_user.alliance == 4 || my_user.alliance == 6)
    {
        return Err(AppError::biz("本盟部落，自行定输赢"));
    }

    let mut result: i16 = 0;
    let mut status: i16 = opponent_user.status;
    let mut method: i16 = 0;
    let mut score_before: i32 = my_user.score;
    let mut opponent_score: i32 = 0;
    let mut is_bzlm = false;

    let mut tx = pool.begin().await?;

    if opponent_check.ok {
        let same_alliance = my_user.alliance == opponent_user.alliance;
        let outcome = if same_alliance {
            self_outcome(state, &my_user, &opponent_user, &round).await?
        } else {
            partner_outcome(state, &my_user, &opponent_user, &round).await?
        };

        result = outcome.result;
        status = outcome.status;
        method = outcome.method;
        score_before = outcome.score_before;
        opponent_score = outcome.opponent_score;
        is_bzlm = outcome.is_bzlm;

        if same_alliance {
            my_user.score += result as i32;
            opponent_user.score -= result as i32;
        } else {
            my_user.partner_score += result as i32;
            opponent_user.partner_score -= result as i32;
        }
        save_clan(&mut tx, &my_user).await?;
        save_clan(&mut tx, &opponent_user).await?;
    } else {
        let worm = opponent_check
            .data
            .get("WORM")
            .and_then(|v| v.as_array())
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        let lock = opponent_check
            .data
            .get("LOCK")
            .and_then(|v| v.as_array())
            .map(|v| !v.is_empty())
            .unwrap_or(false);

        if worm {
            // 旧逻辑：命中寄生虫时，只有本盟是黑白不战/G 盟才标记寄生虫状态，
            // 其他联盟保持对手原状态，不会因为同时存在 LOCK 而改判冻结。
            if my_user.alliance == 4 || my_user.alliance == 6 {
                status = 2;
            }
        } else if lock {
            status = 1;
        }
    }

    insert_record(
        &mut tx,
        &my_tag,
        &opponent_tag,
        round.id,
        score_before,
        result,
        status,
        method,
        is_bzlm,
    )
    .await?;

    insert_record(
        &mut tx,
        &opponent_tag,
        &my_tag,
        round.id,
        opponent_score,
        -result,
        status,
        method,
        is_bzlm,
    )
    .await?;

    tx.commit().await?;

    let record = db::record_get(pool, &my_tag, round.id)
        .await?
        .ok_or_else(|| AppError::biz("登记失败"))?;

    opponent_view(state, &record, &my_user, Some(opponent_score)).await
}
