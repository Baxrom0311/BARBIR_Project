-- 042: every shop an account owns has a tenants row (control plane). Signup and account linking now write it in
-- the same transaction (signup.go, accounts.go); this backfills shops created by a plain web/phone signup before
-- that, which had an account link but no tenants row until a kassa, a plan or the license import created one.
-- Without the row the vendor admin could not run the deletion lifecycle on the shop and billing started late.
INSERT INTO tenants (id, name, owner_account_id, status, created_at)
SELECT DISTINCT ON (s.shop_id) s.shop_id, s.store_name, s.account_id,
       CASE WHEN s.shop_id LIKE 'trial-%' THEN 'trial' ELSE 'active' END, s.linked_at
FROM account_shops s
WHERE s.shop_id <> '' AND length(s.shop_id) <= 200
  AND NOT EXISTS (SELECT 1 FROM tenants t WHERE t.id = s.shop_id)
ORDER BY s.shop_id, s.linked_at
ON CONFLICT (id) DO NOTHING;
