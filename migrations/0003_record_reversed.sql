ALTER TABLE battle_records ADD COLUMN IF NOT EXISTS is_reversed BOOLEAN NOT NULL DEFAULT FALSE;

COMMENT ON COLUMN battle_records.is_reversed IS '该条对战记录是否已被逆转';
