#!/usr/bin/env bash
# 登记主链路冒烟测试。
#
# 前置：
#   1. PostgreSQL 已导入数据，服务已在 $BASE 启动
#   2. 联盟接口已指向 scripts/alliance_mock.py（见 .env）
#   3. PATH 中可用 psql
#
# 用法：bash scripts/smoke.sh

set -uo pipefail

BASE=${BASE:-http://127.0.0.1:8005}
PSQL=${PSQL:-psql}
export PGPASSWORD=${PGPASSWORD:-369}
PGARGS=(-h "${PGHOST:-127.0.0.1}" -U "${PGUSER:-postgres}" -d "${PGDATABASE:-om}" -qtA)

PASS=0
FAIL=0

say() { printf '%s\n' "$*"; }

expect() {
  local name="$1" actual="$2" expected="$3"
  if [ "$actual" = "$expected" ]; then
    PASS=$((PASS + 1))
    say "  PASS  $name"
  else
    FAIL=$((FAIL + 1))
    say "  FAIL  $name  期望[$expected] 实际[$actual]"
  fi
}

json() { python -c "import sys,json;d=json.load(sys.stdin);print($1)" 2>/dev/null || echo "__ERR__"; }

cleanup() {
  "$PSQL" "${PGARGS[@]}" <<'SQL' >/dev/null 2>&1
DELETE FROM score_adjustments WHERE record_id IN (SELECT id FROM battle_records WHERE round_id = 99999999);
DELETE FROM battle_records WHERE round_id = 99999999;
DELETE FROM comeback_tickets WHERE clan_tag IN ('#TEST0001', '#TESTBZ01', '#TESTFREE1');
DELETE FROM admin_logs WHERE subject IN ('#TEST0001', '#TESTBZ01', '#TESTFREE1');
DELETE FROM admin_permissions WHERE admin_id IN (SELECT id FROM accounts WHERE openid = 'TEST-OPENID-1');
DELETE FROM admins WHERE account_id IN (SELECT id FROM accounts WHERE openid = 'TEST-OPENID-1');
DELETE FROM qq_bindings WHERE account_id IN (SELECT id FROM accounts WHERE openid = 'TEST-OPENID-1');
DELETE FROM clan_contacts WHERE clan_tag IN ('#TEST0001', '#TESTBZ01', '#TESTFREE1');
DELETE FROM clans WHERE tag IN ('#TEST0001', '#TESTBZ01', '#TESTFREE1');
DELETE FROM accounts WHERE openid = 'TEST-OPENID-1';
DELETE FROM rounds WHERE id = 99999999;
SQL
}

seed() {
  "$PSQL" "${PGARGS[@]}" <<'SQL' >/dev/null 2>&1
INSERT INTO accounts (openid, nickname, created_at) VALUES ('TEST-OPENID-1', '冒烟联络员', now())
  ON CONFLICT (openid) DO NOTHING;
INSERT INTO clans (tag, name, score, partner_score, alliance, status, created_at, updated_at)
VALUES ('#TEST0001', '冒烟本部', 10, 0, 6, 0, now(), now()),
       ('#TESTBZ01', '冒烟对手', -5, 0, 4, 0, now(), now())
  ON CONFLICT (tag) DO UPDATE SET score = EXCLUDED.score, partner_score = EXCLUDED.partner_score,
    alliance = EXCLUDED.alliance, status = EXCLUDED.status;
INSERT INTO clan_contacts (account_id, clan_tag, created_at)
SELECT id, '#TEST0001', now() FROM accounts WHERE openid = 'TEST-OPENID-1'
ON CONFLICT DO NOTHING;
INSERT INTO admins (account_id, display_name, alliance, created_at)
SELECT id, '冒烟管理员', 0, now() FROM accounts WHERE openid = 'TEST-OPENID-1'
ON CONFLICT (account_id) DO UPDATE SET alliance = 0;
INSERT INTO admin_permissions (admin_id, permission_id)
SELECT a.id, p.id FROM accounts a CROSS JOIN permissions p WHERE a.openid = 'TEST-OPENID-1'
ON CONFLICT DO NOTHING;
INSERT INTO rounds (id, starts_at, is_open, judge_high_wins, created_at)
VALUES (99999999, now() - interval '5 minutes', true, true, now())
ON CONFLICT (id) DO UPDATE SET starts_at = EXCLUDED.starts_at, is_open = true;
SQL
}

say "== 准备测试数据 =="
cleanup
seed

TOKEN=$(cargo run --quiet --bin issue_token -- TEST-OPENID-1 2>/dev/null | tail -1)
[ -n "$TOKEN" ] || { say "无法签发 token，请检查 .env 与数据库"; exit 1; }
AUTH=(-H "token: $TOKEN" -H "Content-Type: application/json")

say "== 健康检查 =="
expect "health code" "$(curl -s "$BASE/health" | json "d['code']")" "True"
expect "当前轮次" "$(curl -s "$BASE/health" | json "d['data']['current_round']")" "99999999"

say "== 鉴权 =="
expect "无 token 返回 401" "$(curl -s -o /dev/null -w '%{http_code}' "$BASE/time/")" "401"
expect "带 token 通过" "$(curl -s "${AUTH[@]}" "$BASE/time/" | json "d['code']")" "True"

say "== 登记主链路 =="
REG=$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","opponent_tag":"#TESTBZ01"}' "$BASE/record/")
expect "登记成功" "$(printf '%s' "$REG" | json "d['code']")" "True"
expect "匹配状态=合作联盟" "$(printf '%s' "$REG" | json "d['data']['state']")" "合作联盟"
expect "对比方式=标签" "$(printf '%s' "$REG" | json "d['data']['method']")" "标签"
expect "双方各一条记录" "$("$PSQL" "${PGARGS[@]}" -c "select count(*) from battle_records where round_id=99999999")" "2"
expect "我方历史积分=0" "$("$PSQL" "${PGARGS[@]}" -c "select score_before from battle_records where round_id=99999999 and clan_tag='#TEST0001'")" "0"

say "== 登记幂等与冲突 =="
expect "重复登记复用原记录" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","opponent_tag":"#TESTBZ01"}' "$BASE/record/" | json "d['code']")" "True"
expect "换对手被拒绝" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","opponent_tag":"#XXX9999"}' "$BASE/record/" | json "d['msg']")" "你已被登记，请联系#TESTBZ01联络员解除登记"
expect "非联络员被拒绝" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TESTFREE1","opponent_tag":"#TEST0001"}' "$BASE/record/" | json "d['msg']")" "你不是该部落联络员~"

say "== 积分修正 =="
expect "修正 +2" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","score":2,"time_offset":0}' "$BASE/score/change/" | json "d['code']")" "True"
expect "重复修正被拒绝" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","score":1,"time_offset":0}' "$BASE/score/change/" | json "d['msg']")" "请查看积分变动是否正确"
expect "撤销修正" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","score":0,"time_offset":0}' "$BASE/score/change/" | json "d['code']")" "True"

say "== 逆转与删除 =="
expect "逆转输赢" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001","time_offset":0}' "$BASE/record/opposite/" | json "d['code']")" "True"
expect "镜像记录同步" "$("$PSQL" "${PGARGS[@]}" -c "select result from battle_records where round_id=99999999 and clan_tag='#TESTBZ01'")" "-1"
expect "删除登记" "$(curl -s "${AUTH[@]}" -X POST -d '{"tag":"#TEST0001"}' "$BASE/record/delete/" | json "d['code']")" "True"
expect "记录已清空" "$("$PSQL" "${PGARGS[@]}" -c "select count(*) from battle_records where round_id=99999999")" "0"
expect "积分回滚" "$("$PSQL" "${PGARGS[@]}" -c "select score || '/' || partner_score from clans where tag='#TEST0001'")" "10/0"

say "== 逆转券 =="
expect "发放 2 张" "$(curl -s "${AUTH[@]}" -X POST -d '{"my_tag":"#TEST0001","num":2}' "$BASE/sure/win/" | json "d['code']")" "True"
expect "未使用汇总" "$(curl -s "${AUTH[@]}" "$BASE/sure/win/all" | json "d['data'][0]['num']")" "2"

say "== 公开接口 =="
expect "标签状态" "$(curl -s "$BASE/tag/TEST0001/" | json "d['code']")" "True"
expect "公开列表非空" "$(curl -s "$BASE/user/all/" | json "len(d['data'])>0")" "True"
expect "APK 版本" "$(curl -s "$BASE/apk/num/" | json "d['code']")" "True"
expect "v1 别名可用" "$(curl -s "${AUTH[@]}" "$BASE/api/v1/health" | json "d['code']")" "True"

say "== 清理测试数据 =="
cleanup

say ""
say "通过 $PASS 项，失败 $FAIL 项"
[ "$FAIL" -eq 0 ] || exit 1
