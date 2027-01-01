package db

import (
	"context"
	_ "embed"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

//go:embed migrations/042_signup_tenants.sql
var signupTenantsSQL string

// ensureTenantSQL creates the control-plane row of a shop an account owns (migration 029); an existing row keeps
// its status and plan (a new one starts as 'trial' for a trial shop id, else 'active', like the 029 backfill), it only gains a name and an owner when it had none.
const ensureTenantSQL = `
INSERT INTO tenants (id, name, owner_account_id, status) VALUES ($1, $2, $3::uuid,
        CASE WHEN $1 LIKE 'trial-%' THEN 'trial' ELSE 'active' END)
ON CONFLICT (id) DO UPDATE SET
    name             = CASE WHEN tenants.name = '' THEN EXCLUDED.name ELSE tenants.name END,
    owner_account_id = COALESCE(tenants.owner_account_id, EXCLUDED.owner_account_id),
    updated_at       = NOW()
WHERE tenants.name = '' OR tenants.owner_account_id IS NULL`

// SignupStore creates an account and links its first (server-minted) shop atomically. PostgreSQL Store only.
type SignupStore interface {
	// CreateAccountWithShop returns ErrPhoneTaken when the phone exists; nothing is written then.
	CreateAccountWithShop(ctx context.Context, phone, passwordHash, shopID, storeName string) (Account, error)
	// ShopStoreName returns the store name of an account link of the shop ("" when none).
	ShopStoreName(ctx context.Context, shopID string) (string, error)
}

func (s *Store) CreateAccountWithShop(ctx context.Context, phone, passwordHash, shopID, storeName string) (Account, error) {
	ctx = WithRLSBypass(ctx) // RLS: signup creates the account and its first shop
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Account{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	a := Account{Phone: phone, PasswordHash: passwordHash}
	err = tx.QueryRow(ctx, `INSERT INTO accounts (phone, password_hash) VALUES ($1, $2) RETURNING id::text`,
		phone, passwordHash).Scan(&a.ID)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" {
		return Account{}, ErrPhoneTaken
	}
	if err != nil {
		return Account{}, err
	}
	if _, err = tx.Exec(ctx, `INSERT INTO account_shops (account_id, shop_id, store_name) VALUES ($1::uuid, $2, $3)`,
		a.ID, shopID, storeName); err != nil {
		return Account{}, err
	}
	if _, err = tx.Exec(ctx, ensureTenantSQL, shopID, storeName, a.ID); err != nil {
		return Account{}, err
	}
	if err = tx.Commit(ctx); err != nil {
		return Account{}, err
	}
	return a, nil
}

func (s *Store) ShopStoreName(ctx context.Context, shopID string) (string, error) {
	ctx = WithRLSBypass(ctx) // RLS: global lookup by explicit shop id
	var name string
	err := s.pool.QueryRow(ctx, `SELECT store_name FROM account_shops WHERE shop_id = $1 ORDER BY (store_name = ''), linked_at LIMIT 1`, shopID).Scan(&name)
	if errors.Is(err, pgx.ErrNoRows) {
		return "", nil
	}
	return name, err
}
