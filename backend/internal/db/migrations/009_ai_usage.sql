-- AI receipt scans per shop and month (migration 009). Only counters: no image or receipt content is stored.
-- Idempotent (safe on every start).
CREATE TABLE IF NOT EXISTS ai_usage (
    shop_id           TEXT   NOT NULL,
    month             DATE   NOT NULL,
    scans             INT    NOT NULL DEFAULT 0,
    prompt_tokens     BIGINT NOT NULL DEFAULT 0,
    completion_tokens BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (shop_id, month)
);
