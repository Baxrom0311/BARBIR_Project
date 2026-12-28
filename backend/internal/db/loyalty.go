package db

import (
	"context"
	"sort"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// LoyaltyStore is the read side of the cafe loyalty ledger (writes come in as loyalty_entry sync events).
// Implemented by both stores.
type LoyaltyStore interface {
	// LoyaltyBalance returns the balance of a normalized phone ("+998 90 123 45 67") in the caller's shop and its
	// newest `limit` entries. An unknown phone is balance 0 with no entries.
	LoyaltyBalance(ctx context.Context, phone string, limit int) (models.LoyaltyBalance, error)
}

var (
	_ LoyaltyStore = (*Store)(nil)
	_ LoyaltyStore = (*LocalStore)(nil)
)

// insertLoyaltyEntry stores one validated entry inside the sync transaction. false = already there (same id, or the
// same sale/kind/phone under another id): nothing changed.
func insertLoyaltyEntry(ctx context.Context, tx pgx.Tx, shop, deviceID string, e models.LoyaltyEntry) (bool, error) {
	createdAt := e.CreatedAt
	if createdAt == "" {
		createdAt = utcNowISO()
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO loyalty_entries (shop_id, id, device_id, phone, delta, sale_id, kind, created_at)
		VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
		ON CONFLICT DO NOTHING
	`, shop, e.ID, deviceID, e.Phone, e.Delta, e.SaleID, e.Kind, createdAt)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

func (s *Store) LoyaltyBalance(ctx context.Context, phone string, limit int) (models.LoyaltyBalance, error) {
	if err := requireShop(ctx); err != nil {
		return models.LoyaltyBalance{}, err
	}
	shop := ShopFrom(ctx)
	out := models.LoyaltyBalance{Phone: phone, Entries: []models.LoyaltyEntry{}}
	if err := s.pool.QueryRow(ctx,
		`SELECT COALESCE(SUM(delta), 0) FROM loyalty_entries WHERE shop_id = $1 AND phone = $2`, shop, phone,
	).Scan(&out.Balance); err != nil {
		return out, err
	}
	if limit <= 0 {
		limit = models.LoyaltyEntriesLimit
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, phone, delta, sale_id, kind, created_at FROM loyalty_entries
		WHERE shop_id = $1 AND phone = $2
		ORDER BY created_at DESC, id DESC
		LIMIT $3
	`, shop, phone, limit)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	for rows.Next() {
		var e models.LoyaltyEntry
		if err := rows.Scan(&e.ID, &e.Phone, &e.Delta, &e.SaleID, &e.Kind, &e.CreatedAt); err != nil {
			return out, err
		}
		out.Entries = append(out.Entries, e)
	}
	return out, rows.Err()
}

// loyaltyDupKey is the (sale, kind, phone) uniqueness key of the JSON store ("" when the entry has no sale).
func loyaltyDupKey(e models.LoyaltyEntry) string {
	if e.SaleID == "" {
		return ""
	}
	return e.SaleID + "\x00" + e.Kind + "\x00" + e.Phone
}

// putLoyaltyLocked is the JSON-store twin of insertLoyaltyEntry (caller holds l.mu). false = already there.
func (l *LocalStore) putLoyaltyLocked(e models.LoyaltyEntry, fallbackCreatedAt string) bool {
	if _, ok := l.data.Loyalty[e.ID]; ok {
		return false
	}
	if k := loyaltyDupKey(e); k != "" {
		for _, old := range l.data.Loyalty {
			if loyaltyDupKey(old) == k {
				return false
			}
		}
	}
	if e.CreatedAt == "" {
		e.CreatedAt = fallbackCreatedAt
	}
	if l.data.Loyalty == nil {
		l.data.Loyalty = make(map[string]models.LoyaltyEntry)
	}
	l.data.Loyalty[e.ID] = e
	return true
}

func (l *LocalStore) LoyaltyBalance(_ context.Context, phone string, limit int) (models.LoyaltyBalance, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	out := models.LoyaltyBalance{Phone: phone, Entries: []models.LoyaltyEntry{}}
	var mine []models.LoyaltyEntry
	for _, e := range l.data.Loyalty {
		if e.Phone == phone {
			out.Balance += e.Delta
			mine = append(mine, e)
		}
	}
	sort.Slice(mine, func(i, j int) bool {
		if mine[i].CreatedAt != mine[j].CreatedAt {
			return mine[i].CreatedAt > mine[j].CreatedAt
		}
		return mine[i].ID > mine[j].ID
	})
	if limit <= 0 {
		limit = models.LoyaltyEntriesLimit
	}
	if len(mine) > limit {
		mine = mine[:limit]
	}
	out.Entries = append(out.Entries, mine...)
	return out, nil
}
