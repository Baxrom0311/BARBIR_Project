-- Public QR menu (cafe module qr_menu, docs/superpowers/specs/2026-12-27-cafe-qr-menu.md). The token lives in the
-- cafe_config entity kind 'qr_menu' (key 'menu', data {"token","title"}); GET /menu/{token} finds the shop by it.
-- A token belongs to at most one shop: the push of a token another shop already holds is rejected before it gets
-- here, this index is the last guard and makes the lookup fast. Runs on every start: idempotent.
CREATE UNIQUE INDEX IF NOT EXISTS cafe_config_qr_menu_token
    ON cafe_config ((data->>'token'))
    WHERE kind = 'qr_menu' AND data IS NOT NULL;
