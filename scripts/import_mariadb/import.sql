-- 从 MariaDB coc 库导入到 PostgreSQL（一次性数据迁移）
\set ON_ERROR_STOP on
SET client_encoding = 'UTF8';
BEGIN;

TRUNCATE rounds, clans, accounts, clan_contacts, admins, admin_permissions,
         admin_logs, battle_records, score_adjustments, comeback_tickets,
         qq_bindings, round_views, app_releases, clan_levels
    RESTART IDENTITY CASCADE;

-- 旧 app_time：time -> starts_at，lock 取反 -> is_open，judge -> judge_high_wins
\copy rounds (id, starts_at, published_at, is_open, judge_high_wins) FROM '.tmp/imp/rounds.tsv' WITH (FORMAT text, NULL 'NULL')
\copy clans (tag, name, score, partner_score, alliance, status, created_at, updated_at) FROM '.tmp/imp/clans.tsv' WITH (FORMAT text, NULL 'NULL')
\copy accounts (id, openid, nickname) FROM '.tmp/imp/accounts.tsv' WITH (FORMAT text, NULL 'NULL')
\copy clan_contacts (account_id, clan_tag) FROM '.tmp/imp/clan_contacts.tsv' WITH (FORMAT text, NULL 'NULL')
\copy admins (account_id, display_name, alliance) FROM '.tmp/imp/admins.tsv' WITH (FORMAT text, NULL 'NULL')
\copy admin_permissions (admin_id, permission_id) FROM '.tmp/imp/admin_permissions.tsv' WITH (FORMAT text, NULL 'NULL')
\copy admin_logs (id, content, subject, admin_name, created_at) FROM '.tmp/imp/admin_logs.tsv' WITH (FORMAT text, NULL 'NULL')
\copy battle_records (id, clan_tag, opponent_tag, round_id, score_before, result, status, method, is_bzlm_union, created_at) FROM '.tmp/imp/battle_records.tsv' WITH (FORMAT text, NULL 'NULL')
\copy score_adjustments (record_id, score, created_at) FROM '.tmp/imp/score_adjustments.tsv' WITH (FORMAT text, NULL 'NULL')
\copy comeback_tickets (id, clan_tag, round_id, created_at) FROM '.tmp/imp/comeback_tickets.tsv' WITH (FORMAT text, NULL 'NULL')
\copy qq_bindings (qq, account_id) FROM '.tmp/imp/qq_bindings.tsv' WITH (FORMAT text, NULL 'NULL')
\copy round_views (id, account_id, created_at) FROM '.tmp/imp/round_views.tsv' WITH (FORMAT text, NULL 'NULL')
\copy app_releases (id, build_number, download_url) FROM '.tmp/imp/app_releases.tsv' WITH (FORMAT text, NULL 'NULL')
\copy clan_levels (clan_tag, th16_count, th15_count, experience, updated_at) FROM '.tmp/imp/clan_levels.tsv' WITH (FORMAT text, NULL 'NULL')

SELECT setval('accounts_id_seq',          (SELECT MAX(id) FROM accounts));
SELECT setval('admin_logs_id_seq',        (SELECT MAX(id) FROM admin_logs));
SELECT setval('battle_records_id_seq',    (SELECT MAX(id) FROM battle_records));
SELECT setval('comeback_tickets_id_seq',  (SELECT MAX(id) FROM comeback_tickets));
SELECT setval('round_views_id_seq',       (SELECT MAX(id) FROM round_views));
SELECT setval('app_releases_id_seq',      (SELECT MAX(id) FROM app_releases));

COMMIT;
