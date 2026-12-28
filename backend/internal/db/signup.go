package db

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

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
