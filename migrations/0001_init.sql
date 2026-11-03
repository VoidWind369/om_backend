-- =============================================================================
-- om_backend 初始结构
--
-- 命名原则：表名/字段名直接表达业务语义，不再沿用 Django 的 choices 后缀。
--   旧 app_user              -> clans            部落（不是登录用户）
--   旧 app_openid            -> accounts         微信/QQ 登录身份（不是 openid 字段本身）
--   旧 app_openid_user       -> clan_contacts    身份与部落的联络员关系
--   旧 app_record            -> battle_records   对战登记记录
--   旧 app_time              -> rounds           轮次
--   旧 app_scorechange       -> score_adjustments 单条记录的积分修正
--   旧 app_surewin           -> comeback_tickets 逆转券
--   旧 app_qq                -> qq_bindings      QQ 与身份绑定
--   旧 app_timelook          -> round_views      轮次查看日志
--   旧 app_apknum            -> app_releases     APK 版本信息
--   旧 app_userlevel         -> clan_levels      部落等级信息
--
-- 枚举数值保持与旧库完全一致，便于历史数据无损迁移。
-- =============================================================================

CREATE TABLE rounds (
    id               BIGINT PRIMARY KEY,
    starts_at        TIMESTAMP NOT NULL,
    published_at     TIMESTAMP NULL,
    is_open          BOOLEAN NOT NULL DEFAULT FALSE,
    judge_high_wins  BOOLEAN NOT NULL DEFAULT TRUE,
    created_at       TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai')
);

COMMENT ON TABLE rounds IS '对战轮次；is_open = 旧 lock 字段取反，judge_high_wins = 旧 judge';
COMMENT ON COLUMN rounds.id IS '轮次号，历史数据为 YYYYMMDD';
COMMENT ON COLUMN rounds.published_at IS '旧 time_jin，50 时间发布';

CREATE TABLE clans (
    tag            TEXT PRIMARY KEY,
    name           TEXT NOT NULL DEFAULT '',
    score          INTEGER NOT NULL DEFAULT 0,
    partner_score  INTEGER NOT NULL DEFAULT 0,
    alliance       SMALLINT NOT NULL DEFAULT 0,
    status         SMALLINT NOT NULL DEFAULT 0,
    created_at     TIMESTAMP NULL,
    updated_at     TIMESTAMP NULL,
    CONSTRAINT clans_alliance_range CHECK (alliance BETWEEN 0 AND 7),
    CONSTRAINT clans_status_range CHECK (status BETWEEN 0 AND 3)
);

COMMENT ON TABLE clans IS '部落档案；旧 app_user 表，存的不是登录用户';
COMMENT ON COLUMN clans.tag IS '部落标签，形如 #2Y0LUYQ8，主键';
COMMENT ON COLUMN clans.alliance IS '联盟：0 积分O盟 1 橘盟互刷 2 积分N盟 3 积分晋盟 4 黑白不战 5 未加盟 6 积分G盟 7 互刷Z盟';
COMMENT ON COLUMN clans.status IS '状态：0 正常 1 冻结 2 寄生虫 3 未加盟';

CREATE INDEX idx_clans_status_score ON clans (status, score);
CREATE INDEX idx_clans_alliance ON clans (alliance);

CREATE TABLE accounts (
    id          BIGSERIAL PRIMARY KEY,
    openid      TEXT NOT NULL UNIQUE,
    nickname    TEXT NULL,
    created_at  TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai')
);

COMMENT ON TABLE accounts IS '登录身份；旧 app_openid 表，一行代表一个微信用户（未来可扩展 QQ 机器人等前端）';
COMMENT ON COLUMN accounts.openid IS '微信小程序 openid，旧 app_openid.openid';

CREATE TABLE clan_contacts (
    account_id  BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    clan_tag    TEXT NOT NULL REFERENCES clans (tag) ON DELETE CASCADE,
    created_at  TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai'),
    PRIMARY KEY (account_id, clan_tag)
);

COMMENT ON TABLE clan_contacts IS '联络员关系；旧 app_openid_user 多对多中间表';

CREATE TABLE permissions (
    id    SMALLINT PRIMARY KEY,
    code  TEXT NOT NULL UNIQUE,
    name  TEXT NOT NULL
);

INSERT INTO permissions (id, code, name) VALUES
    (1, 'add_admin_user',      '添加管理员'),
    (2, 'add_clan',            '添加部落'),
    (3, 'add_worm',            '添加寄生虫'),
    (4, 'add_round',           '添加时间'),
    (5, 'update_clan_status',  '修改部落状态'),
    (6, 'delete_record',       '删除部落记录'),
    (7, 'update_score',        '修改积分'),
    (8, 'publish_time',        '发布40时间');

COMMENT ON TABLE permissions IS '后台权限字典；旧 app_adminpower';

CREATE TABLE admins (
    account_id    BIGINT PRIMARY KEY REFERENCES accounts (id) ON DELETE RESTRICT,
    display_name  TEXT NULL,
    alliance      SMALLINT NOT NULL DEFAULT 0,
    created_at    TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai')
);

COMMENT ON TABLE admins IS '管理员；旧 app_admin，一条记录对应一个 accounts';

CREATE TABLE admin_permissions (
    admin_id       BIGINT NOT NULL REFERENCES admins (account_id) ON DELETE CASCADE,
    permission_id  SMALLINT NOT NULL REFERENCES permissions (id) ON DELETE RESTRICT,
    PRIMARY KEY (admin_id, permission_id)
);

CREATE TABLE admin_logs (
    id          BIGSERIAL PRIMARY KEY,
    content     TEXT NOT NULL,
    subject     TEXT NULL,
    admin_name  TEXT NULL,
    created_at  TIMESTAMP NULL
);

COMMENT ON TABLE admin_logs IS '后台操作日志；旧 app_adminlog，identification 改名 subject';

CREATE INDEX idx_admin_logs_created_at ON admin_logs (created_at DESC);

CREATE TABLE battle_records (
    id               BIGSERIAL PRIMARY KEY,
    clan_tag         TEXT NULL,
    opponent_tag     TEXT NULL,
    round_id         BIGINT NULL REFERENCES rounds (id) ON DELETE RESTRICT,
    score_before     INTEGER NOT NULL DEFAULT 0,
    result           SMALLINT NOT NULL DEFAULT 0,
    status           SMALLINT NOT NULL DEFAULT 0,
    method           SMALLINT NOT NULL DEFAULT 0,
    is_bzlm_union    BOOLEAN NOT NULL DEFAULT FALSE,
    created_at       TIMESTAMP NULL,
    CONSTRAINT battle_records_result_range CHECK (result BETWEEN -1 AND 2),
    CONSTRAINT battle_records_status_range CHECK (status BETWEEN 0 AND 4),
    CONSTRAINT battle_records_method_range CHECK (method BETWEEN 0 AND 4),
    CONSTRAINT battle_records_clan_round_uniq UNIQUE (clan_tag, round_id)
);

COMMENT ON TABLE battle_records IS '对战登记记录；旧 app_record。双方各一条镜像记录';
COMMENT ON COLUMN battle_records.clan_tag IS '我方部落标签（旧 tag），不设外键以保留已注销部落的历史';
COMMENT ON COLUMN battle_records.opponent_tag IS '对方部落标签（旧 opponent_clan_id）';
COMMENT ON COLUMN battle_records.score_before IS '登记时的历史积分（旧 historical_score）';
COMMENT ON COLUMN battle_records.result IS '-1 输 0 默认 1 赢 2 寄生虫';
COMMENT ON COLUMN battle_records.status IS '0 本盟匹配 1 对手冻结 2 寄生虫 3 匹配失败 4 合作联盟';
COMMENT ON COLUMN battle_records.method IS '0 默认 1 积分 2 标签 3 连输 4 保赢';
COMMENT ON COLUMN battle_records.is_bzlm_union IS '旧 is_bzlm，任一方为黑白不战时置真';

CREATE INDEX idx_battle_records_round ON battle_records (round_id);
CREATE INDEX idx_battle_records_clan ON battle_records (clan_tag, round_id DESC);
CREATE INDEX idx_battle_records_opponent ON battle_records (opponent_tag, round_id DESC);
CREATE INDEX idx_battle_records_round_result ON battle_records (round_id, result);

CREATE TABLE score_adjustments (
    record_id   BIGINT PRIMARY KEY REFERENCES battle_records (id) ON DELETE RESTRICT,
    score       INTEGER NOT NULL,
    created_at  TIMESTAMP NULL
);

COMMENT ON TABLE score_adjustments IS '单条对战记录的积分修正；旧 app_scorechange';

CREATE TABLE comeback_tickets (
    id          BIGSERIAL PRIMARY KEY,
    clan_tag    TEXT NOT NULL REFERENCES clans (tag) ON DELETE CASCADE,
    round_id    BIGINT NULL REFERENCES rounds (id) ON DELETE CASCADE,
    created_at  TIMESTAMP NULL,
    CONSTRAINT comeback_tickets_clan_round_uniq UNIQUE (clan_tag, round_id)
);

COMMENT ON TABLE comeback_tickets IS '逆转券；旧 app_surewin';

CREATE TABLE qq_bindings (
    qq          TEXT PRIMARY KEY,
    account_id  BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    created_at  TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai')
);

COMMENT ON TABLE qq_bindings IS 'QQ 与登录身份绑定；旧 app_qq';

CREATE INDEX idx_qq_bindings_account ON qq_bindings (account_id);

CREATE TABLE round_views (
    id          BIGSERIAL PRIMARY KEY,
    account_id  BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    created_at  TIMESTAMP NULL
);

COMMENT ON TABLE round_views IS '轮次查看日志；旧 app_timelook';

CREATE INDEX idx_round_views_account ON round_views (account_id, created_at DESC);

CREATE TABLE app_releases (
    id            BIGSERIAL PRIMARY KEY,
    build_number  INTEGER NOT NULL,
    download_url  TEXT NOT NULL
);

COMMENT ON TABLE app_releases IS 'APK 版本信息；旧 app_apknum';

CREATE TABLE clan_levels (
    clan_tag     TEXT PRIMARY KEY,
    th16_count   INTEGER NOT NULL DEFAULT 0,
    th15_count   INTEGER NOT NULL DEFAULT 0,
    experience   INTEGER NOT NULL DEFAULT 0,
    updated_at   TIMESTAMP NULL
);

COMMENT ON TABLE clan_levels IS '部落等级信息；旧 app_userlevel，当前业务未暴露接口，保留待用';
