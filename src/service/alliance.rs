//! 联盟账户状态判定。
//!
//! 对应旧 `app/common.py::judge_tag_all_state`：并行请求各联盟的标签查询接口，
//! 结合本地库状态，得出该部落当前是否可用于登记，并顺手修正本地档案。

use serde_json::{json, Map, Value};

use crate::db;
use crate::error::{AppError, AppResult};
use crate::models::{alliance_label, clan_status_token, Clan};
use crate::service::matchmaking::normalize_for_lookup;
use crate::state::AppState;

#[derive(Debug, Default)]
struct UpstreamResult {
    index: usize,
    key: String,
    name: String,
    state: String,
    union: String,
    alliance_code: i16,
}

pub struct AllianceCheck {
    /// 旧字段 code：true 表示该部落状态正常可用于登记
    pub ok: bool,
    pub msg: String,
    pub data: Value,
    /// 判定后的本地档案（存在或刚被创建）
    pub clan: Option<Clan>,
}

pub async fn judge_tag_all_state(state: &AppState, raw_tag: &str) -> AppResult<AllianceCheck> {
    let pool = &state.pool;
    let normalized = normalize_for_lookup(raw_tag);

    // 并行请求联盟接口，任一失败都按旧文案报错
    let mut handles = Vec::new();
    for (index, source) in state.config.alliance_sources.iter().enumerate() {
        let client = state.http.clone();
        let url = format!("{}{}", source.base_url, normalized);
        let key = source.key.clone();
        let alliance_code = source.alliance_code;
        handles.push(tokio::spawn(async move {
            let response = client.get(&url).send().await?.json::<Value>().await?;
            let name = response
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let state_text = response
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let union = response
                .get("union")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Ok::<UpstreamResult, reqwest::Error>(UpstreamResult {
                index,
                key,
                name,
                state: state_text,
                union,
                alliance_code,
            })
        }));
    }

    let mut upstream = Vec::new();
    for (index, handle) in handles.into_iter().enumerate() {
        match handle.await {
            Ok(Ok(value)) => upstream.push(value),
            _ => {
                let key = &state.config.alliance_sources[index].key;
                return Err(AppError::biz(format!("{key}盟接口错误，联系管理")));
            }
        }
    }
    upstream.sort_by_key(|item| item.index);

    let local_tag = format!("#{normalized}");
    let mut clan = db::clan_get(pool, &local_tag).await?;

    let mut data = json!({
        "tag": local_tag,
        "name": "",
        "partner_score": clan.as_ref().map(|c| c.partner_score).unwrap_or(0),
        "OK": [],
        "LOCK": [],
        "WORM": [],
    });
    let mut ok_list: Vec<String> = Vec::new();
    let mut lock_list: Vec<String> = Vec::new();
    let mut worm_list: Vec<String> = Vec::new();
    let mut resolved_name = String::new();
    let mut alliance_code: i16 = 0;

    // 本地库状态
    let local_state = match &clan {
        Some(item) => {
            if item.is_cross_alliance_sensitive() {
                if item.status == 0 {
                    db::clan_set_status(pool, &item.tag, 1).await?;
                    clan = db::clan_get(pool, &item.tag).await?;
                }
            }
            let status = clan.as_ref().map(|c| c.status).unwrap_or(3);
            clan_status_token(status).to_string()
        }
        None => "FALSE".to_string(),
    };

    let mut entries: Vec<(String, String, String, i16)> = upstream
        .iter()
        .map(|item| {
            (
                item.key.clone(),
                item.name.clone(),
                item.state.to_uppercase(),
                item.alliance_code,
            )
        })
        .collect();

    // 本地档案作为第三个数据源，键名保持旧值 o
    let local_union = clan
        .as_ref()
        .map(|c| alliance_label(c.alliance).to_string())
        .unwrap_or_default();
    let local_name = clan.as_ref().map(|c| c.name.clone()).unwrap_or_default();
    entries.push(("o".to_string(), local_name, local_state, 0));

    for (index, name, mut state_text, code) in entries {
        if !name.is_empty() && resolved_name.is_empty() {
            resolved_name = name;
        }
        if let Some(current) = &clan {
            if current.is_cross_alliance_sensitive() {
                if current.status != 2 && index == "o" {
                    state_text = "FALSE".to_string();
                }
            }
        }
        if state_text == "OK" && index != "o" {
            alliance_code = code;
        }
        let union_text = if index == "o" {
            local_union.clone()
        } else {
            upstream
                .iter()
                .find(|item| item.key == index)
                .map(|item| item.union.clone())
                .unwrap_or_default()
        };
        match state_text.as_str() {
            "OK" => ok_list.push(union_text),
            "LOCK" => lock_list.push(union_text),
            "WORM" => worm_list.push(union_text),
            _ => {}
        }
    }

    data["OK"] = json!(ok_list);
    data["LOCK"] = json!(lock_list);
    data["WORM"] = json!(worm_list);
    if let Some(map) = data.as_object_mut() {
        map.insert("name".to_string(), json!(resolved_name));
    }

    let mut ok = false;
    let mut msg = "部落状态异常".to_string();

    if ok_list.len() == 1 && worm_list.is_empty() {
        ok = true;
        msg = "账户正常".to_string();
        if alliance_code > 0 {
            match db::clan_get(pool, &local_tag).await? {
                Some(mut existing) => {
                    existing.status = 0;
                    existing.name = resolved_name.clone();
                    existing.alliance = alliance_code;
                    db::clan_save(pool, &existing).await?;
                }
                None => {
                    db::clan_create(
                        pool,
                        &local_tag,
                        &resolved_name,
                        alliance_code,
                        0,
                        0,
                    )
                    .await?;
                }
            }
        }
    } else if ok_list.len() > 1 {
        msg = format!("该部落在{}均有正常账户", wrap_brackets(&ok_list));
    } else if !ok_list.is_empty() && !worm_list.is_empty() {
        msg = format!(
            "部落在{}是正常账户，在{}是寄生虫账户",
            wrap_brackets(&ok_list),
            wrap_brackets(&worm_list)
        );
    }

    let clan = db::clan_get(pool, &local_tag).await?;

    Ok(AllianceCheck {
        ok,
        msg,
        data,
        clan,
    })
}

fn wrap_brackets(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("[{item}]"))
        .collect::<Vec<_>>()
        .join("")
}

/// 把联盟查询结果里的 OK/LOCK/WORM 列表暴露给旧前端，字段名保持原样
#[allow(dead_code)]
pub fn empty_lists() -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("OK".into(), json!([]));
    map.insert("LOCK".into(), json!([]));
    map.insert("WORM".into(), json!([]));
    map
}
