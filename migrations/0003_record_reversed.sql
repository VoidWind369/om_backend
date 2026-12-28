ALTER TABLE battle_records ADD COLUMN IF NOT EXISTS reverse_count INTEGER NOT NULL DEFAULT 0;

COMMENT ON COLUMN battle_records.reverse_count IS '该条对战记录被逆转的次数';
