package db

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// ErrAccountNotFound is returned by FindAccountByPhone for an unknown phone.
var ErrAccountNotFound = errors.New("account not found")

// ErrPhoneTaken is returned by CreateAccount when the phone is already registered (lost a race).
var ErrPhoneTaken = errors.New("phone already registered")

type Account struct {
	ID           string
	Phone        string
	PasswordHash string
}

type AccountShop struct {
	ShopID    string
	StoreName string
}

// AccountStore is implemented by the PostgreSQL Store only. Handlers detect it with a type assertion and
// answer 501 accounts_require_postgresql otherwise.
type AccountStore interface {
	FindAccountByPhone(ctx context.Context, phone string) (Account, error)
	CreateAccount(ctx context.Context, phone, passwordHash string) (Account, error)
	// LinkShop is an idempotent upsert; an empty storeName keeps the stored name.
	LinkShop(ctx context.Context, accountID, shopID, storeName string) error
	ListAccountShops(ctx context.Context, accountID string) ([]AccountShop, error)
}

func (s *Store) FindAccountByPhone(ctx context.Context, phone string) (Account, error) {
	ctx = WithRLSBypass(ctx) // RLS: global login lookup (before any shop is known)
	var a Account
	err := s.pool.QueryRow(ctx, `SELECT id::text, phone, password_hash FROM accounts WHERE phone = $1`, phone).
		Scan(&a.ID, &a.Phone, &a.PasswordHash)
	if errors.Is(err, pgx.ErrNoRows) {
		return Account{}, ErrAccountNotFound
	}
	return a, err
}

func (s *Store) CreateAccount(ctx context.Context, phone, passwordHash string) (Account, error) {
	ctx = WithRLSBypass(ctx) // RLS: global account bootstrap
	a := Account{Phone: phone, PasswordHash: passwordHash}
	err := s.pool.QueryRow(ctx, `INSERT INTO accounts (phone, password_hash) VALUES ($1, $2) RETURNING id::text`,
		phone, passwordHash).Scan(&a.ID)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" {
		return Account{}, ErrPhoneTaken
	}
	return a, err
}

func (s *Store) LinkShop(ctx context.Context, accountID, shopID, storeName string) error {
	ctx = WithRLSBypass(ctx) // RLS: account <-> shop link names the shop explicitly
	_, err := s.pool.Exec(ctx, `
INSERT INTO account_shops (account_id, shop_id, store_name) VALUES ($1::uuid, $2, $3)
ON CONFLICT (account_id, shop_id) DO UPDATE
SET store_name = CASE WHEN EXCLUDED.store_name <> '' THEN EXCLUDED.store_name ELSE account_shops.store_name END`,
		accountID, shopID, storeName)
	if err != nil {
		return err
	}
	// The shop also gets its control-plane row (idempotent; a re-link repeats it harmlessly).
	_, err = s.pool.Exec(ctx, ensureTenantSQL, shopID, storeName, accountID)
	return err
}

func (s *Store) ListAccountShops(ctx context.Context, accountID string) ([]AccountShop, error) {
	ctx = WithRLSBypass(ctx) // RLS: an account's shops, across shops by design
	rows, err := s.pool.Query(ctx, `SELECT shop_id, store_name FROM account_shops WHERE account_id = $1::uuid ORDER BY linked_at, shop_id`, accountID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []AccountShop{}
	for rows.Next() {
		var x AccountShop
		if err := rows.Scan(&x.ShopID, &x.StoreName); err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	return out, rows.Err()
}
