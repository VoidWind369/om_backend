//! 领域模型与枚举。
//!
//! 数值编码与旧库完全一致，保证历史数据与旧前端无需改动。

use chrono::{FixedOffset, NaiveDateTime, TimeZone, Utc};
use serde::Serialize;

/// 联盟
pub const ALLIANCE_LABELS: [&str; 8] = [
    "积分O盟",
    "橘盟互刷",
    "积分N盟",
    "积分晋盟",
    "黑白不战",
    "未加盟",
    "积分G盟",
    "互刷Z盟",
];

/// 部落状态
pub const CLAN_STATUS_LABELS: [&str; 4] = ["正常", "冻结", "寄生虫", "未加盟"];

/// 对战结果
pub fn result_label(v: i16) -> &'static str {
    match v {
        -1 => "输",
        0 => "默认",
        1 => "赢",
        2 => "寄生虫",
        _ => "",
    }
}

/// 匹配状态
pub fn record_status_label(v: i16) -> &'static str {
    match v {
        0 => "本盟匹配",
        1 => "对手冻结",
        2 => "寄生虫",
        3 => "匹配失败",
        4 => "合作联盟",
        _ => "",
    }
}

/// 对比方式
pub fn method_label(v: i16) -> &'static str {
    match v {
        0 => "默认",
        1 => "积分",
        2 => "标签",
        3 => "连输",
        4 => "保赢",
        _ => "",
    }
}

pub fn alliance_label(v: i16) -> &'static str {
    ALLIANCE_LABELS.get(v as usize).copied().unwrap_or("")
}

pub fn clan_status_label(v: i16) -> &'static str {
    CLAN_STATUS_LABELS.get(v as usize).copied().unwrap_or("")
}

/// 联盟接口协议里的状态字。旧实现 `state_name = ['OK','LOCK','WORM','FALSE']`，
/// 本地档案作为第三个数据源参与判定时必须用这套字面量，不能用中文展示标签。
pub fn clan_status_token(v: i16) -> &'static str {
    match v {
        0 => "OK",
        1 => "LOCK",
        2 => "WORM",
        _ => "FALSE",
    }
}

/// 后台权限编号
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    AddAdmin = 1,
    AddClan = 2,
    AddWorm = 3,
    AddRound = 4,
    UpdateClanStatus = 5,
    DeleteRecord = 6,
    UpdateScore = 7,
    PublishTime = 8,
}

impl Permission {
    pub fn code(self) -> i16 {
        self as i16
    }

    pub fn name(self) -> &'static str {
        match self {
            Permission::AddAdmin => "添加管理员",
            Permission::AddClan => "添加部落",
            Permission::AddWorm => "添加寄生虫",
            Permission::AddRound => "添加时间",
            Permission::UpdateClanStatus => "修改部落状态",
            Permission::DeleteRecord => "删除部落记录",
            Permission::UpdateScore => "修改积分",
            Permission::PublishTime => "发布40时间",
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Clan {
    pub tag: String,
    pub name: String,
    pub score: i32,
    pub partner_score: i32,
    pub alliance: i16,
    pub status: i16,
    pub created_at: Option<NaiveDateTime>,
    pub updated_at: Option<NaiveDateTime>,
}

impl Clan {
    pub fn is_cross_alliance_sensitive(&self) -> bool {
        self.alliance == 4 || self.alliance == 6
    }
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Round {
    pub id: i64,
    pub starts_at: NaiveDateTime,
    pub published_at: Option<NaiveDateTime>,
    pub is_open: bool,
    pub judge_high_wins: bool,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BattleRecord {
    pub id: i64,
    pub clan_tag: Option<String>,
    pub opponent_tag: Option<String>,
    pub round_id: Option<i64>,
    pub score_before: i32,
    pub result: i16,
    pub status: i16,
    pub method: i16,
    pub is_bzlm_union: bool,
    pub reverse_count: i32,
    pub created_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Account {
    pub id: i64,
    pub openid: String,
    pub nickname: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AdminRow {
    pub account_id: i64,
    pub display_name: Option<String>,
    pub alliance: i16,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScoreAdjustment {
    pub record_id: i64,
    pub score: i32,
    pub created_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ComebackTicket {
    pub id: i64,
    pub clan_tag: String,
    pub round_id: Option<i64>,
    pub created_at: Option<NaiveDateTime>,
}

/// 统一使用东八区朴素时间，对齐旧 Django `USE_TZ = False` + Asia/Shanghai
pub fn now_cn() -> NaiveDateTime {
    let offset = FixedOffset::east_opt(8 * 3600).expect("valid offset");
    Utc::now().with_timezone(&offset).naive_local()
}

pub fn fmt_date(value: Option<NaiveDateTime>) -> Option<String> {
    value.map(|v| v.format("%Y-%m-%d").to_string())
}

pub fn fmt_date_compact(value: Option<NaiveDateTime>) -> Option<String> {
    value.map(|v| v.format("%Y%m%d").to_string())
}

pub fn fmt_datetime(value: Option<NaiveDateTime>) -> Option<String> {
    value.map(|v| v.format("%Y-%m-%d %H:%M:%S").to_string())
}

pub fn fmt_iso(value: Option<NaiveDateTime>) -> Option<String> {
    value.map(|v| v.format("%Y-%m-%dT%H:%M:%S").to_string())
}

pub fn parse_datetime(raw: &str) -> Option<NaiveDateTime> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d",
        "%Y/%m/%d",
    ] {
        if let Ok(v) = NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(v);
        }
        if let Ok(d) = chrono::NaiveDate::parse_from_str(raw, fmt) {
            return d.and_hms_opt(0, 0, 0);
        }
    }
    // 带 Z / 时区偏移的 ISO 时间
    if let Ok(v) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(v.naive_local());
    }
    None
}

/// 旧版 serializer 里 `format="%Y%m%d"`、`%Y-%m-%d` 的日期字符串
pub fn round_id_from_datetime(value: NaiveDateTime) -> i64 {
    value.format("%Y%m%d").to_string().parse().unwrap_or(0)
}

pub fn local_from_timestamp(secs: f64) -> Option<NaiveDateTime> {
    let offset = FixedOffset::east_opt(8 * 3600)?;
    let dt = chrono::DateTime::from_timestamp(secs as i64, 0)?;
    Some(dt.with_timezone(&offset).naive_local())
}

#[allow(dead_code)]
pub fn timestamp_of(value: NaiveDateTime) -> i64 {
    let offset = FixedOffset::east_opt(8 * 3600).expect("valid offset");
    offset
        .from_local_datetime(&value)
        .single()
        .map(|v| v.timestamp())
        .unwrap_or(0)
}
