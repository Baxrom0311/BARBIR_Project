package db

import "strings"

// latestExpiryLocked maps product id to the expiry date of its latest dated delivery (JSON-file mode).
// The caller holds l.mu.
func (l *LocalStore) latestExpiryLocked() map[string]string {
	type best struct{ createdAt, date string }
	found := map[string]best{}
	for _, rec := range l.data.Intakes {
		d := strings.TrimSpace(rec.ExpiryDate)
		if d == "" {
			continue
		}
		if cur, ok := found[rec.ProductID]; !ok || rec.CreatedAt > cur.createdAt {
			found[rec.ProductID] = best{createdAt: rec.CreatedAt, date: d}
		}
	}
	out := make(map[string]string, len(found))
	for id, b := range found {
		out[id] = b.date
	}
	return out
}
