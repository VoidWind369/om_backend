#!/usr/bin/env bash
# 从 MariaDB coc 库导出各表为 TSV（batch 模式自带转义，兼容 PG COPY text 格式）
#
# 用法（在仓库根目录执行）：
#   bash scripts/import_mariadb/export.sh
#   PGCLIENTENCODING=UTF8 psql -h 127.0.0.1 -U postgres -d om -f scripts/import_mariadb/import.sql
#
# 注意：import.sql 会先 TRUNCATE 目标表，导入前务必 pg_dump 备份。
set -euo pipefail
MB="/c/Program Files/MariaDB 13.0/bin/mariadb.exe"
OUT=".tmp/imp"
mkdir -p "$OUT"
run() {
  local file="$1"; shift
  "$MB" -h 127.0.0.1 -uroot -p369 --batch --skip-column-names \
        --default-character-set=utf8mb4 -e "$1" > "$OUT/$file"
  printf '%-22s %8s 行\n' "$file" "$(wc -l < "$OUT/$file")"
}

run rounds.tsv "SELECT id, \`time\`, time_jin, IF(\`lock\`=0,1,0), judge FROM coc.app_time ORDER BY id"
run clans.tsv "SELECT tag, name, score, partner_score, unionchoices, statechoices, create_time, modify_time FROM coc.app_user ORDER BY tag"
run accounts.tsv "SELECT id, openid, name FROM coc.app_openid ORDER BY id"
run clan_contacts.tsv "SELECT openid_id, user_id FROM coc.app_openid_user ORDER BY id"
run admins.tsv "SELECT openid_id, name, unionchoices FROM coc.app_admin ORDER BY openid_id"
run admin_permissions.tsv "SELECT admin_id, adminpower_id FROM coc.app_admin_admin_power ORDER BY id"
run admin_logs.tsv "SELECT id, content, identification, admin_name, create_time FROM coc.app_adminlog ORDER BY id"
run battle_records.tsv "SELECT id, tag, opponent_clan_id, time_id, historical_score, resultchoices, statechoices, methodchoices, is_bzlm, create_time FROM coc.app_record ORDER BY id"
run score_adjustments.tsv "SELECT record_id, score, create_time FROM coc.app_scorechange ORDER BY record_id"
run comeback_tickets.tsv "SELECT id, tag_id, time_id, create_time FROM coc.app_surewin ORDER BY id"
run qq_bindings.tsv "SELECT qq, openid_id FROM coc.app_qq ORDER BY qq"
run round_views.tsv "SELECT id, openid_id, create_time FROM coc.app_timelook ORDER BY id"
run app_releases.tsv "SELECT id, num, url FROM coc.app_apknum ORDER BY id"
run clan_levels.tsv "SELECT tag, level_16, level_15, experience, modify_time FROM coc.app_userlevel ORDER BY tag"
