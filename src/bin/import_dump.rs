//! 旧库数据迁移：解析 Navicat 导出的 MySQL 转储，写入 PostgreSQL 新结构。
//!
//! 用法：
//!   cargo run --bin import_dump -- --dump ../coc/coc.sql --truncate
//!
//! 说明：
//! - 只读取 `INSERT INTO` 语句，逐表按外键顺序导入；
//! - 考试模块（app_questionchecked / app_answers / app_examinerecord）按需求跳过；
//! - 所有值以文本绑定并在 SQL 中显式转型，避免 MySQL/PG 类型差异导致失败。

use std::collections::HashMap;
use std::env;
use std::fs::File;
use std::io::{BufRead, BufReader};

use chrono::NaiveDateTime;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

const BATCH: usize = 500;

#[derive(Debug)]
struct Args {
    dump: String,
    database_url: String,
    truncate: bool,
    stats_only: bool,
}

fn parse_args() -> Args {
    let mut dump = "../coc/coc.sql".to_string();
    let mut database_url = env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:369@127.0.0.1:5432/om".to_string());
    let mut truncate = false;
    let mut stats_only = false;

    let mut iter = env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--dump" => dump = iter.next().unwrap_or(dump),
            "--database-url" => {
                database_url = iter.next().unwrap_or(database_url);
            }
            "--truncate" => truncate = true,
            "--stats-only" => stats_only = true,
            "--help" | "-h" => {
                println!("用法: import_dump [--dump 路径] [--database-url URL] [--truncate] [--stats-only]");
                std::process::exit(0);
            }
            other => {
                eprintln!("未知参数: {other}");
                std::process::exit(2);
            }
        }
    }

    Args {
        dump,
        database_url,
        truncate,
        stats_only,
    }
}

/// 扫描建表语句，得到每张表的列顺序
fn read_schema(path: &str) -> std::io::Result<HashMap<String, Vec<String>>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut schema: HashMap<String, Vec<String>> = HashMap::new();
    let mut current: Option<String> = None;

    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("CREATE TABLE `") {
            let name = rest.split('`').next().unwrap_or("").to_string();
            if name.starts_with("app_") {
                schema.entry(name.clone()).or_default();
                current = Some(name);
            } else {
                current = None;
            }
            continue;
        }
        if let Some(table) = &current {
            if trimmed.starts_with('`') {
                let column = trimmed[1..].split('`').next().unwrap_or("").to_string();
                schema.entry(table.clone()).or_default().push(column);
            } else if trimmed.starts_with(')') {
                current = None;
            }
        }
    }

    Ok(schema)
}

/// 解析 `INSERT INTO \`t\` VALUES (..),(..);` 中的元组
fn parse_tuples(line: &str) -> Vec<Vec<Option<String>>> {
    let Some(values_pos) = line.find(" VALUES ") else {
        return Vec::new();
    };
    let bytes = line.as_bytes();
    let mut index = values_pos + " VALUES ".len();
    let mut rows = Vec::new();

    while index < bytes.len() {
        // 跳到下一个 '('
        while index < bytes.len() && bytes[index] != b'(' {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        index += 1;

        let mut fields = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        let mut was_quoted = false;

        while index < bytes.len() {
            let ch = bytes[index];
            if quoted {
                match ch {
                    b'\\' => {
                        index += 1;
                        if index < bytes.len() {
                            let escaped = bytes[index];
                            match escaped {
                                b'n' => current.push('\n'),
                                b'r' => current.push('\r'),
                                b't' => current.push('\t'),
                                b'0' => current.push('\0'),
                                b'Z' => current.push('\u{1a}'),
                                other => current.push(other as char),
                            }
                        }
                        index += 1;
                    }
                    b'\'' => {
                        // '' 视作转义的单引号
                        if index + 1 < bytes.len() && bytes[index + 1] == b'\'' {
                            current.push('\'');
                            index += 2;
                        } else {
                            quoted = false;
                            index += 1;
                        }
                    }
                    _ => push_utf8(&mut current, bytes, &mut index),
                }
                continue;
            }

            match ch {
                b'\'' => {
                    quoted = true;
                    was_quoted = true;
                    index += 1;
                }
                b',' | b')' => {
                    let text = if was_quoted {
                        current.clone()
                    } else {
                        current.trim().to_string()
                    };
                    if !was_quoted && text.eq_ignore_ascii_case("NULL") {
                        fields.push(None);
                    } else {
                        fields.push(Some(text));
                    }
                    current.clear();
                    was_quoted = false;
                    let end = ch == b')';
                    index += 1;
                    if end {
                        break;
                    }
                }
                b' ' | b'\t' => {
                    index += 1;
                }
                _ => {
                    push_utf8(&mut current, bytes, &mut index);
                }
            }
        }

        rows.push(fields);
        if index < bytes.len() && bytes[index] == b',' {
            index += 1;
        }
    }

    rows
}

/// 按 UTF-8 边界推进，避免中文被按字节截断
fn push_utf8(buffer: &mut String, bytes: &[u8], index: &mut usize) {
    let rest = &bytes[*index..];
    let width = utf8_width(rest[0]);
    let end = (*index + width).min(bytes.len());
    buffer.push_str(&String::from_utf8_lossy(&bytes[*index..end]));
    *index = end;
}

fn utf8_width(byte: u8) -> usize {
    if byte < 0x80 {
        1
    } else if byte >> 5 == 0b110 {
        2
    } else if byte >> 4 == 0b1110 {
        3
    } else if byte >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

fn col<'a>(columns: &[String], row: &'a [Option<String>], name: &str) -> Option<&'a str> {
    let index = columns.iter().position(|item| item == name)?;
    row.get(index).and_then(|value| value.as_deref())
}

fn flag(value: Option<&str>, default: bool) -> String {
    match value.map(|v| v.trim()) {
        Some("1") => "true".into(),
        Some("0") => "false".into(),
        Some("true") | Some("false") => value.unwrap().to_string(),
        _ => if default { "true" } else { "false" }.to_string(),
    }
}

fn time_text(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("NULL") || raw.starts_with("0000-00-00") {
        return None;
    }
    Some(raw.to_string())
}

fn parse_time(value: Option<&str>) -> Option<NaiveDateTime> {
    let raw = time_text(value)?;
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(&raw, fmt) {
            return Some(parsed);
        }
        if let Ok(date) = chrono::NaiveDate::parse_from_str(&raw, "%Y-%m-%d") {
            return date.and_hms_opt(0, 0, 0);
        }
    }
    None
}

fn int_text(value: Option<&str>, default: i64) -> String {
    match value.map(|v| v.trim()) {
        Some(v) if !v.is_empty() => v.to_string(),
        _ => default.to_string(),
    }
}

/// 逐表导入
async fn import_table(
    pool: &PgPool,
    path: &str,
    table: &str,
    _columns: &[String],
    target_cols: &[&str],
    casts: &[&str],
    conflict: &str,
    map: impl Fn(&[Option<String>]) -> Option<Vec<Option<String>>>,
) -> anyhow::Result<u64> {
    let file = File::open(path)?;
    let reader = BufReader::with_capacity(1 << 20, file);
    let mut batch: Vec<Vec<Option<String>>> = Vec::with_capacity(BATCH);
    let mut total = 0u64;

    for line in reader.lines() {
        let line = line?;
        if !line.starts_with("INSERT INTO `") {
            continue;
        }
        let Some(tail) = line.get(13..) else {
            continue;
        };
        if !tail.starts_with(table) {
            continue;
        }
        let rest = &tail[table.len()..];
        if !rest.starts_with('`') {
            continue; // 表名前缀相同（如 app_admin 与 app_adminlog）
        }
        for row in parse_tuples(&line) {
            if let Some(mapped) = map(&row) {
                batch.push(mapped);
            }
        }
        if batch.len() >= BATCH {
            flush(pool, target_cols, casts, conflict, &batch).await?;
            total += batch.len() as u64;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        total += batch.len() as u64;
        flush(pool, target_cols, casts, conflict, &batch).await?;
    }

    println!("  {table:<24} -> {:<18} {total} 行", target_cols[0..1].join(""));
    Ok(total)
}

async fn flush(
    pool: &PgPool,
    target_cols: &[&str],
    casts: &[&str],
    conflict: &str,
    rows: &[Vec<Option<String>>],
) -> anyhow::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let width = target_cols.len();
    let mut sql = format!(
        "INSERT INTO {} ({}) VALUES ",
        target_table(target_cols),
        target_cols.join(", ")
    );

    let mut param = 1;
    for row in rows {
        if row.len() != width {
            anyhow::bail!(
                "列数不匹配: 期望 {width}, 实际 {} ({:?})",
                row.len(),
                row
            );
        }
        sql.push('(');
        for (index, _) in row.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push_str(&format!("${param}::{}", casts[index]));
            param += 1;
        }
        sql.push_str("),");
    }
    sql.pop();
    sql.push(' ');
    sql.push_str(conflict);

    let mut query = sqlx::query(&sql);
    for row in rows {
        for value in row {
            query = query.bind(value.clone());
        }
    }
    query.execute(pool).await?;
    Ok(())
}

/// 由目标列名反查目标表（导入脚本内部使用）
fn target_table(cols: &[&str]) -> &'static str {
    if cols.contains(&"starts_at") {
        "rounds"
    } else if cols.contains(&"partner_score") {
        "clans"
    } else if cols.contains(&"nickname") {
        "accounts"
    } else if cols.contains(&"display_name") {
        "admins"
    } else if cols.contains(&"permission_id") {
        "admin_permissions"
    } else if cols.contains(&"is_bzlm_union") {
        "battle_records"
    } else if cols.contains(&"record_id") {
        "score_adjustments"
    } else if cols.contains(&"build_number") {
        "app_releases"
    } else if cols.contains(&"experience") {
        "clan_levels"
    } else if cols.contains(&"code") {
        "permissions"
    } else if cols.first() == Some(&"qq") {
        "qq_bindings"
    } else if cols.contains(&"clan_tag") && cols.contains(&"round_id") {
        "comeback_tickets"
    } else if cols.contains(&"clan_tag") && cols.contains(&"account_id") {
        "clan_contacts"
    } else if cols.contains(&"account_id") {
        "round_views"
    } else if cols.contains(&"content") {
        "admin_logs"
    } else {
        "unknown"
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = parse_args();

    println!("读取转储: {}", args.dump);
    let schema = read_schema(&args.dump)?;
    println!("发现 {} 张旧表", schema.len());

    if args.stats_only {
        for (name, columns) in &schema {
            println!("{name}: {} 列 -> {:?}", columns.len(), columns);
        }
        return Ok(());
    }

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&args.database_url)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    println!("数据库结构已就绪");

    if args.truncate {
        println!("清空目标表 ...");
        sqlx::query(
            "TRUNCATE TABLE score_adjustments, battle_records, comeback_tickets, \
             admin_permissions, admins, admin_logs, clan_contacts, qq_bindings, round_views, \
             clan_levels, app_releases, accounts, clans, rounds RESTART IDENTITY CASCADE",
        )
        .execute(&pool)
        .await?;
    }

    let empty: Vec<String> = Vec::new();
    let cols = |name: &str| schema.get(name).unwrap_or(&empty).clone();
    let import_time = om_backend::models::now_cn()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    // 1. 轮次
    if schema.contains_key("app_time") {
        let columns = cols("app_time");
        import_table(
            &pool,
            &args.dump,
            "app_time",
            &columns,
            &["id", "starts_at", "published_at", "is_open", "judge_high_wins", "created_at"],
            &["bigint", "timestamp", "timestamp", "boolean", "boolean", "timestamp"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let starts_at = parse_time(col(&columns, row, "time"))
                    .or_else(|| parse_time(col(&columns, row, "starts_at")))?;
                Some(vec![
                    Some(id.to_string()),
                    Some(starts_at.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                    parse_time(col(&columns, row, "time_jin"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                    Some(
                        if flag(col(&columns, row, "lock"), true) == "true" {
                            "false".to_string()
                        } else {
                            "true".to_string()
                        },
                    ),
                    Some(flag(col(&columns, row, "judge"), true)),
                    Some(starts_at.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 2. 部落
    if schema.contains_key("app_user") {
        let columns = cols("app_user");
        import_table(
            &pool,
            &args.dump,
            "app_user",
            &columns,
            &["tag", "name", "score", "partner_score", "alliance", "status", "created_at", "updated_at"],
            &["text", "text", "integer", "integer", "smallint", "smallint", "timestamp", "timestamp"],
            "ON CONFLICT (tag) DO NOTHING",
            |row| {
                let tag = col(&columns, row, "tag")?;
                Some(vec![
                    Some(tag.to_string()),
                    Some(col(&columns, row, "name").unwrap_or("").to_string()),
                    Some(int_text(col(&columns, row, "score"), 0)),
                    Some(int_text(col(&columns, row, "partner_score"), 0)),
                    Some(int_text(col(&columns, row, "unionchoices"), 0)),
                    Some(int_text(col(&columns, row, "statechoices"), 0)),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                    parse_time(col(&columns, row, "modify_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 3. 身份
    if schema.contains_key("app_openid") {
        let columns = cols("app_openid");
        import_table(
            &pool,
            &args.dump,
            "app_openid",
            &columns,
            &["id", "openid", "nickname", "created_at"],
            &["bigint", "text", "text", "timestamp"],
            "ON CONFLICT (openid) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let openid = col(&columns, row, "openid")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(openid.to_string()),
                    col(&columns, row, "name").map(str::to_string),
                    Some(import_time.clone()),
                ])
            },
        )
        .await?;
    }

    // 4. 权限字典（保持旧 id 与名称）
    if schema.contains_key("app_adminpower") {
        let columns = cols("app_adminpower");
        import_table(
            &pool,
            &args.dump,
            "app_adminpower",
            &columns,
            &["id", "code", "name"],
            &["smallint", "text", "text"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let name = col(&columns, row, "name")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(format!("legacy_{id}")),
                    Some(name.to_string()),
                ])
            },
        )
        .await?;
    }

    // 5. 管理员
    if schema.contains_key("app_admin") {
        let columns = cols("app_admin");
        import_table(
            &pool,
            &args.dump,
            "app_admin",
            &columns,
            &["account_id", "display_name", "alliance", "created_at"],
            &["bigint", "text", "smallint", "timestamp"],
            "ON CONFLICT (account_id) DO NOTHING",
            |row| {
                let account_id = col(&columns, row, "openid_id")?;
                Some(vec![
                    Some(account_id.to_string()),
                    col(&columns, row, "name").map(str::to_string),
                    Some(int_text(col(&columns, row, "unionchoices"), 0)),
                    Some(import_time.clone()),
                ])
            },
        )
        .await?;
    }

    // 6. 管理员权限关系
    if schema.contains_key("app_admin_admin_power") {
        let columns = cols("app_admin_admin_power");
        import_table(
            &pool,
            &args.dump,
            "app_admin_admin_power",
            &columns,
            &["admin_id", "permission_id"],
            &["bigint", "smallint"],
            "ON CONFLICT DO NOTHING",
            |row| {
                let admin_id = col(&columns, row, "admin_id")?;
                let permission_id = col(&columns, row, "adminpower_id")?;
                Some(vec![Some(admin_id.to_string()), Some(permission_id.to_string())])
            },
        )
        .await?;
    }

    // 7. 联络员关系
    if schema.contains_key("app_openid_user") {
        let columns = cols("app_openid_user");
        import_table(
            &pool,
            &args.dump,
            "app_openid_user",
            &columns,
            &["account_id", "clan_tag", "created_at"],
            &["bigint", "text", "timestamp"],
            "ON CONFLICT DO NOTHING",
            |row| {
                let account_id = col(&columns, row, "openid_id")?;
                let clan_tag = col(&columns, row, "user_id")?;
                Some(vec![
                    Some(account_id.to_string()),
                    Some(clan_tag.to_string()),
                    Some(import_time.clone()),
                ])
            },
        )
        .await?;
    }

    // 8. 对战记录
    if schema.contains_key("app_record") {
        let columns = cols("app_record");
        import_table(
            &pool,
            &args.dump,
            "app_record",
            &columns,
            &[
                "id",
                "clan_tag",
                "opponent_tag",
                "round_id",
                "score_before",
                "result",
                "status",
                "method",
                "is_bzlm_union",
                "created_at",
            ],
            &["bigint", "text", "text", "bigint", "integer", "smallint", "smallint", "smallint", "boolean", "timestamp"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                Some(vec![
                    Some(id.to_string()),
                    col(&columns, row, "tag").map(str::to_string),
                    col(&columns, row, "opponent_clan_id").map(str::to_string),
                    col(&columns, row, "time_id").map(str::to_string),
                    Some(int_text(col(&columns, row, "historical_score"), 0)),
                    Some(int_text(col(&columns, row, "resultchoices"), 0)),
                    Some(int_text(col(&columns, row, "statechoices"), 0)),
                    Some(int_text(col(&columns, row, "methodchoices"), 0)),
                    Some(flag(col(&columns, row, "is_bzlm"), false)),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 9. 积分修正
    if schema.contains_key("app_scorechange") {
        let columns = cols("app_scorechange");
        import_table(
            &pool,
            &args.dump,
            "app_scorechange",
            &columns,
            &["record_id", "score", "created_at"],
            &["bigint", "integer", "timestamp"],
            "ON CONFLICT (record_id) DO NOTHING",
            |row| {
                let record_id = col(&columns, row, "record_id")?;
                Some(vec![
                    Some(record_id.to_string()),
                    Some(int_text(col(&columns, row, "score"), 0)),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 10. 逆转券
    if schema.contains_key("app_surewin") {
        let columns = cols("app_surewin");
        import_table(
            &pool,
            &args.dump,
            "app_surewin",
            &columns,
            &["id", "clan_tag", "round_id", "created_at"],
            &["bigint", "text", "bigint", "timestamp"],
            "ON CONFLICT DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let clan_tag = col(&columns, row, "tag_id")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(clan_tag.to_string()),
                    col(&columns, row, "time_id").map(str::to_string),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 11. QQ 绑定
    if schema.contains_key("app_qq") {
        let columns = cols("app_qq");
        import_table(
            &pool,
            &args.dump,
            "app_qq",
            &columns,
            &["qq", "account_id", "created_at"],
            &["text", "bigint", "timestamp"],
            "ON CONFLICT (qq) DO NOTHING",
            |row| {
                let qq = col(&columns, row, "qq")?;
                let account_id = col(&columns, row, "openid_id")?;
                Some(vec![
                    Some(qq.to_string()),
                    Some(account_id.to_string()),
                    Some(import_time.clone()),
                ])
            },
        )
        .await?;
    }

    // 12. 操作日志
    if schema.contains_key("app_adminlog") {
        let columns = cols("app_adminlog");
        import_table(
            &pool,
            &args.dump,
            "app_adminlog",
            &columns,
            &["id", "content", "subject", "admin_name", "created_at"],
            &["bigint", "text", "text", "text", "timestamp"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let content = col(&columns, row, "content")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(content.to_string()),
                    col(&columns, row, "identification").map(str::to_string),
                    col(&columns, row, "admin_name").map(str::to_string),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 13. 轮次查看日志
    if schema.contains_key("app_timelook") {
        let columns = cols("app_timelook");
        import_table(
            &pool,
            &args.dump,
            "app_timelook",
            &columns,
            &["id", "account_id", "created_at"],
            &["bigint", "bigint", "timestamp"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                let account_id = col(&columns, row, "openid_id")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(account_id.to_string()),
                    parse_time(col(&columns, row, "create_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 14. 部落等级
    if schema.contains_key("app_userlevel") {
        let columns = cols("app_userlevel");
        import_table(
            &pool,
            &args.dump,
            "app_userlevel",
            &columns,
            &["clan_tag", "th16_count", "th15_count", "experience", "updated_at"],
            &["text", "integer", "integer", "integer", "timestamp"],
            "ON CONFLICT (clan_tag) DO NOTHING",
            |row| {
                let tag = col(&columns, row, "tag")?;
                Some(vec![
                    Some(tag.to_string()),
                    Some(int_text(col(&columns, row, "level_16"), 0)),
                    Some(int_text(col(&columns, row, "level_15"), 0)),
                    Some(int_text(col(&columns, row, "experience"), 0)),
                    parse_time(col(&columns, row, "modify_time"))
                        .map(|value| value.format("%Y-%m-%d %H:%M:%S%.f").to_string()),
                ])
            },
        )
        .await?;
    }

    // 15. APK 版本
    if schema.contains_key("app_apknum") {
        let columns = cols("app_apknum");
        import_table(
            &pool,
            &args.dump,
            "app_apknum",
            &columns,
            &["id", "build_number", "download_url"],
            &["bigint", "integer", "text"],
            "ON CONFLICT (id) DO NOTHING",
            |row| {
                let id = col(&columns, row, "id")?;
                Some(vec![
                    Some(id.to_string()),
                    Some(int_text(col(&columns, row, "num"), 0)),
                    Some(col(&columns, row, "url").unwrap_or("").to_string()),
                ])
            },
        )
        .await?;
    }

    // 重置自增序列
    for (table, column) in [
        ("accounts", "id"),
        ("battle_records", "id"),
        ("admin_logs", "id"),
        ("round_views", "id"),
        ("app_releases", "id"),
        ("comeback_tickets", "id"),
    ] {
        let sql = format!(
            "SELECT setval(pg_get_serial_sequence('{table}', '{column}'), \
             COALESCE((SELECT max({column}) FROM {table}), 1), true)"
        );
        let _ = sqlx::query(&sql).execute(&pool).await;
    }

    println!("\n导入完成，统计：");
    for (table, label) in [
        ("clans", "部落"),
        ("accounts", "身份"),
        ("clan_contacts", "联络员"),
        ("battle_records", "对战记录"),
        ("rounds", "轮次"),
        ("admins", "管理员"),
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&pool)
            .await?;
        println!("  {label:<8} {count}");
    }

    Ok(())
}
