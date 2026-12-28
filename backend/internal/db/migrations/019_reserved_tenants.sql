-- Number 019 is reserved for the tenants / billing schema (docs/research/saas-architecture.md, Faza 1). This
-- documented no-op keeps the version sequence gap-free until that file lands. Replacing it later is safe: the
-- checksum changes, so the new SQL is applied (migrations must stay idempotent).
SELECT 1;
