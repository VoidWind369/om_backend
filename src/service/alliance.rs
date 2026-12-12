//! 联盟账户状态判定。
//!
//! 对应旧 `app/common.py::judge_tag_all_state`：并行请求各联盟的标签查询接口，
//! 结合本地库状态，得出该部落当前是否可用于登记，并顺手修正本地档案。

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::db;
use crate::error::{AppError, AppResult};
use crate::models::{alliance_label, clan_status_token, Clan};
use crate::service::matchmaking::normalize_for_lookup;
use crate::state::AppState;

/// 联盟上游返回的统一字段规范（tag/name/state/union）。
/// 严格反序列化：缺字段 / 字段类型不对 / 非对象一律视为上游故障，报「X盟接口错误」。
/// 禁止用 `#[serde(default)]` 把异常响应填成空串——那会让上游故障伪装成「部落不存在」。
#[derive(Debug, Deserialize)]
struct UpstreamAlliance {
    name: String,
    state: String,
    union: String,
}

#[derive(Debug, Default)]
struct UpstreamResult {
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

    // 与老项目 coc/app/common.py::judge_tag_all_state 完全一致：
    // 串行请求各联盟接口（先 G 后 BZLM），任一上游失败（连接/超时/非 JSON）
    // 立即整体报错「{key}盟接口错误，联系管理」。唯一增强：报错前把真实原因
    // （状态码 / 响应体片段）打进日志——老项目直接吞掉异常，这里只增可观测性，
    // 不改变用户可见行为。
    let mut upstream = Vec::new();
    for source in state.config.alliance_sources.iter() {
        let url = format!("{}{}", source.base_url, normalized);
        let key = source.key.clone();
        let alliance_code = source.alliance_code;

        let resp = match state.http.get(&url).send().await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(key = %key, url = %url, error = %e, "联盟上游请求失败（连接/超时/DNS）");
                return Err(AppError::biz(format!("{key}盟接口错误，联系管理")));
            }
        };
        let status = resp.status();
        let body = match resp.text().await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(key = %key, url = %url, status = %status, error = %e, "读取联盟上游响应体失败");
                return Err(AppError::biz(format!("{key}盟接口错误，联系管理")));
            }
        };
        let parsed: UpstreamAlliance = match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(e) => {
                let snippet: String = body.chars().take(200).collect();
                tracing::warn!(
                    key = %key, url = %url, status = %status, body = %snippet, error = %e,
                    "联盟上游返回体不是合法 JSON（疑似 HTML 错误页）"
                );
                return Err(AppError::biz(format!("{key}盟接口错误，联系管理")));
            }
        };
        upstream.push(UpstreamResult {
            key,
            name: parsed.name,
            state: parsed.state,
            union: parsed.union,
            alliance_code,
        });
    }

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

#[cfg(test)]
mod tests {
    use super::UpstreamAlliance;

    /// 上游返回体缺字段/类型错/非对象必须解析失败，绝不能被 `#[serde(default)]`
    /// 填成空串静默吞掉——那会把「上游故障」伪装成「部落不存在」，掩盖真实原因。
    #[test]
    fn upstream_alliance_rejects_missing_or_wrong_fields() {
        // 正常体：三个字段齐全且为字符串
        assert!(serde_json::from_str::<UpstreamAlliance>(
            r#"{"name":"部落","state":"OK","union":"G盟"}"#
        )
        .is_ok());
        // 缺 state：必须失败（旧 serde(default) 会填成空串 → 静默当成查不到）
        assert!(
            serde_json::from_str::<UpstreamAlliance>(r#"{"name":"部落","union":"G盟"}"#).is_err()
        );
        // 缺 union：必须失败
        assert!(
            serde_json::from_str::<UpstreamAlliance>(r#"{"name":"部落","state":"OK"}"#).is_err()
        );
        // 字段类型错（state 给数字）：必须失败
        assert!(serde_json::from_str::<UpstreamAlliance>(
            r#"{"name":"部落","state":1,"union":"G盟"}"#
        )
        .is_err());
        // 非对象（数组/字符串/null）：必须失败
        assert!(serde_json::from_str::<UpstreamAlliance>("[]").is_err());
        assert!(serde_json::from_str::<UpstreamAlliance>("null").is_err());
    }
}
