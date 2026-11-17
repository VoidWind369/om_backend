-- 网站登录码（验证码）。
--
-- 登录流程：玩家在 QQ 私聊机器人发送「登录」→ 后端为他的身份生成 6 位登录码
-- → 玩家在网站登录页填「身份号 + 登录码」→ 校验通过后才签发 token。
--
-- 一条码只用一次；同一身份生成新码时旧码立即作废；连续输错 5 次作废。
CREATE TABLE IF NOT EXISTS login_codes (
    id              BIGSERIAL PRIMARY KEY,
    account_id      BIGINT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    -- 统一存大写，校验时把用户输入也转大写，做到不区分大小写
    code            TEXT NOT NULL,
    expires_at      TIMESTAMP NOT NULL,
    used_at         TIMESTAMP NULL,
    failed_attempts SMALLINT NOT NULL DEFAULT 0,
    created_at      TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'Asia/Shanghai')
);

-- 取「某身份最新一条有效码」是登录校验的热路径
CREATE INDEX IF NOT EXISTS login_codes_account_idx
    ON login_codes (account_id, created_at DESC);

COMMENT ON TABLE login_codes IS '网站登录码；由 QQ 机器人私聊「登录」生成，网站凭身份号+登录码换取 token';
COMMENT ON COLUMN login_codes.code IS '6 位登录码，统一大写存储，校验时不区分大小写';
COMMENT ON COLUMN login_codes.failed_attempts IS '连续输错次数，达到 5 次该码作废';
