//! 输出结构。字段名与旧 DRF 序列化结果保持一致，避免前端改代码。

use serde_json::{json, Map, Value};

use crate::db;
use crate::error::AppResult;
use crate::models::{
    alliance_label, clan_status_label, fmt_date, fmt_iso, method_label, record_status_label,
    result_label, BattleRecord,
};
use crate::state::AppState;

#[derive(Default)]
pub struct RecordViewOptions {
    pub opponent_score: Option<i32>,
    pub opponent_last_state: Option<String>,
    pub losenum: Option<Vec<i64>>,
    pub my_clan_name: Option<String>,
}

/// 旧 `UserNameSerializer`：{name, tag, union, state}
pub async fn clan_brief(state: &AppState, tag: &str) -> AppResult<Value> {
    let Some(clan) = db::clan_get(&state.pool, tag).await? else {
        return Ok(Value::Null);
    };
    Ok(json!({
        "name": clan.name,
        "tag": clan.tag,
        "union": alliance_label(clan.alliance),
        "state": clan_status_label(clan.status),
    }))
}

pub async fn record_view(
    state: &AppState,
    record: &BattleRecord,
    options: RecordViewOptions,
) -> AppResult<Value> {
    let mut map = Map::new();
    map.insert("id".into(), json!(record.id));
    map.insert("tag".into(), json!(record.clan_tag));
    map.insert("historical_score".into(), json!(record.score_before));
    map.insert("create_time".into(), json!(fmt_date(record.created_at)));
    map.insert("time".into(), json!(record.round_id));
    map.insert(
        "opponent_clan".into(),
        match record.opponent_tag.as_deref() {
            Some(tag) => clan_brief(state, tag).await?,
            None => Value::Null,
        },
    );
    map.insert("state".into(), json!(record_status_label(record.status)));
    map.insert("result".into(), json!(result_label(record.result)));
    map.insert("reverse_count".into(), json!(record.reverse_count));
    map.insert("method".into(), json!(method_label(record.method)));
    map.insert("is_bzlm".into(), json!(record.is_bzlm_union));

    if let Some(value) = options.opponent_score {
        map.insert("opponent_score".into(), json!(value));
    }
    if let Some(value) = options.opponent_last_state {
        map.insert("opponent_last_state".into(), json!(value));
    }
    if let Some(value) = options.losenum {
        map.insert("losenum".into(), json!(value));
    }
    if let Some(value) = options.my_clan_name {
        map.insert("my_clan_name".into(), json!(value));
    }

    // 旧 ScoreChangeSerializer：{score, create_time, record: {tag}}
    if let Some(adjustment) = db::score_adjustment_get(&state.pool, record.id).await? {
        map.insert(
            "scorechange".into(),
            json!({
                "record": { "tag": record.clan_tag },
                "score": adjustment.score,
                "create_time": fmt_iso(adjustment.created_at),
            }),
        );
    }

    Ok(Value::Object(map))
}

pub async fn record_views(
    state: &AppState,
    records: &[BattleRecord],
) -> AppResult<Vec<Value>> {
    let mut views = Vec::with_capacity(records.len());
    for record in records {
        views.push(record_view(state, record, RecordViewOptions::default()).await?);
    }
    Ok(views)
}
