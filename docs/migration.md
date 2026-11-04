# 数据迁移手册

从旧 MySQL（`coc` 库，Navicat 转储 `coc.sql`）迁移到 PostgreSQL（`om` 库）。

## 一、前置准备

1. PostgreSQL 已安装并创建库与账号：

```sql
CREATE DATABASE om ENCODING 'UTF8';
-- 建议为生产单独建账号，不要使用 postgres 超级用户
CREATE USER om_app WITH PASSWORD '***';
GRANT ALL PRIVILEGES ON DATABASE om TO om_app;
\c om
GRANT ALL ON SCHEMA public TO om_app;
```

2. 旧库导出（若尚未导出）：

```bash
mysqldump -h 127.0.0.1 -u coc -p --default-character-set=utf8mb4 \
  --single-transaction --no-tablespaces coc > coc.sql
```

3. 旧库仍在运行时，建议先停写（维护窗口）再导出，避免导入期间数据漂移。

## 二、导入

```bash
cargo build --release --bin import_dump
DATABASE_URL='postgres://om_app:***@127.0.0.1:5432/om' \
  ./target/release/import_dump --dump /path/coc.sql --truncate
```

导入器行为：

- 自动执行 `migrations/` 建表；
- 只处理 `INSERT INTO` 语句，按外键顺序逐表写入；
- **跳过考试模块**：`app_questionchecked`、`app_answers`、`app_examinerecord`；
- 保留旧枚举数值、旧主键 ID（部落标签、轮次号、账号 ID、管理员 ID、记录 ID）；
- 旧库缺失的时间字段（如 `accounts.created_at`）以导入时刻补齐；
- 导入完成后重置自增序列。

`--stats-only` 可先查看解析到的旧表与列，不写库。

## 三、数据校验

```sql
-- 行数比对（与 MySQL 侧 count(*) 对比）
SELECT 'clans', count(*) FROM clans
UNION ALL SELECT 'accounts', count(*) FROM accounts
UNION ALL SELECT 'clan_contacts', count(*) FROM clan_contacts
UNION ALL SELECT 'battle_records', count(*) FROM battle_records
UNION ALL SELECT 'rounds', count(*) FROM rounds
UNION ALL SELECT 'admins', count(*) FROM admins
UNION ALL SELECT 'admin_logs', count(*) FROM admin_logs
UNION ALL SELECT 'score_adjustments', count(*) FROM score_adjustments
UNION ALL SELECT 'qq_bindings', count(*) FROM qq_bindings;

-- 积分分布抽样（应与旧库一致）
SELECT tag, name, score, partner_score, alliance, status
FROM clans ORDER BY score ASC LIMIT 20;

-- 轮次开启状态（旧 lock=0 -> is_open=true）
SELECT id, starts_at, is_open, judge_high_wins FROM rounds ORDER BY id DESC LIMIT 10;

-- 重复/空值检查
SELECT count(*) FROM battle_records WHERE clan_tag IS NULL;            -- 应等于旧库空标签数
SELECT clan_tag, round_id, count(*) FROM battle_records
WHERE clan_tag IS NOT NULL AND round_id IS NOT NULL
GROUP BY 1,2 HAVING count(*) > 1;                                      -- 应为 0
```

应用层校验：

```bash
bash scripts/smoke.sh
```

## 四、切换

1. 反向代理上游从 `127.0.0.1:8005`（旧 gunicorn）切到新服务（同端口启动时可直接替换进程）。
2. `JWT_SECRET` 必须保持默认（`md5("leinuococ")`）或与旧环境一致，否则已登录用户会 401。
3. 观察日志与关键接口：`/bot/session`、`/record/`、`/record/now/time/`。
4. 旧服务保持可启动状态至少一个轮次周期，便于回滚。

## 五、回滚

新服务只读 PostgreSQL、不回写 MySQL，因此回滚只需：

1. 停止新服务，启动旧 gunicorn；
2. 反向代理切回旧进程；
3. MySQL 数据未受影响（迁移窗口内如有新登记，需要人工按 `admin_logs` / `battle_records` 补录）。

## 六、注意事项

- **时区**：旧 Django `USE_TZ=False` + `Asia/Shanghai`，新库所有时间均为东八区朴素时间，迁移不改变时刻值。
- **唯一约束**：`battle_records (clan_tag, round_id)`；PG 中 `NULL` 不参与唯一性判断，与旧 MySQL 一致。
- **外键策略**：`battle_records.clan_tag` 不设外键（保留已注销部落的历史记录）；`score_adjustments` 对记录为 `RESTRICT`（与旧 `PROTECT` 一致）。
- **考试模块**：未导入。若后续需要，可单独导出并新增迁移。
- **APK / 部落等级**：已导入，接口仅开放 APK 查询。
- **性能**：`/user/all/` 在 1.1 万部落规模下约 0.3s；如后续增长，建议改为分页或加缓存。
