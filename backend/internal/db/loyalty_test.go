package db

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

const loyaltyPhone = "+998 90 123 45 67"

func loyaltyEv(evID, id, phone, kind, sale string, delta int64, created string) models.OutboxEvent {
	return ev(evID, "loyalty_entry", `{"id":"`+id+`","phone":"`+phone+`","delta":`+itoa(int(delta))+
		`,"sale_id":"`+sale+`","kind":"`+kind+`","created_at":"`+created+`"}`)
}

// loyaltyBatch: earn 5 000 (sale A), spend 4 000 + earn 200 (sale B), its refund reversal +3 800, a replay of the
// first entry under a new event id, the same (sale, kind, phone) under another id, and two malformed lines.
func loyaltyBatch() []models.OutboxEvent {
	return []models.OutboxEvent{
		loyaltyEv("e1", "l1", "901234567", "earn", "saleA", 5000, "2026-12-26T10:00:00Z"),
		loyaltyEv("e2", "l2", loyaltyPhone, "spend", "saleB", -4000, "2026-12-26T11:00:00Z"),
		loyaltyEv("e3", "l3", loyaltyPhone, "earn", "saleB", 200, "2026-12-26T11:00:00Z"),
		loyaltyEv("e4", "l4", loyaltyPhone, "refund_reversal", "saleB", 3800, "2026-12-26T12:00:00Z"),
		loyaltyEv("e1b", "l1", loyaltyPhone, "earn", "saleA", 5000, "2026-12-26T10:00:00Z"),
		loyaltyEv("e5", "l5-other-id", loyaltyPhone, "earn", "saleA", 5000, "2026-12-26T10:00:00Z"),
		loyaltyEv("bad1", "l6", "123", "earn", "saleC", 1, ""),
		loyaltyEv("bad2", "l7", loyaltyPhone, "earn", "saleD", -1, ""),
	}
}

func checkLoyalty(t *testing.T, ls LoyaltyStore, ctx context.Context, eff *SyncEffects, pulled []models.PullEvent) {
	t.Helper()
	if strings.Join(eff.RejectedIDs, ",") != "bad1,bad2" {
		t.Fatalf("rejected = %v", eff.RejectedIDs)
	}
	bal, err := ls.LoyaltyBalance(ctx, loyaltyPhone, 20)
	if err != nil {
		t.Fatal(err)
	}
	if bal.Balance != 5000 || len(bal.Entries) != 4 || bal.Phone != loyaltyPhone {
		t.Fatalf("balance = %+v", bal)
	}
	if bal.Entries[0].ID != "l4" || bal.Entries[3].ID != "l1" {
		t.Fatalf("newest first: %+v", bal.Entries)
	}
	if one, _ := ls.LoyaltyBalance(ctx, loyaltyPhone, 1); len(one.Entries) != 1 || one.Balance != 5000 {
		t.Fatalf("limit: %+v", one)
	}
	if none, _ := ls.LoyaltyBalance(ctx, "+998 91 000 00 01", 20); none.Balance != 0 || none.Entries == nil || len(none.Entries) != 0 {
		t.Fatalf("unknown phone: %+v", none)
	}
	// Relayed to the other kassas exactly once per ledger line (replays and duplicates are not logged).
	var relayed []string
	for _, p := range pulled {
		if p.EventType == "loyalty_entry" {
			relayed = append(relayed, p.EventID)
		}
	}
	if strings.Join(relayed, ",") != "e1,e2,e3,e4" {
		t.Fatalf("relayed = %v", relayed)
	}
}

func TestLocalLoyaltyLedger(t *testing.T) {
	path := filepath.Join(t.TempDir(), "l.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", loyaltyBatch())
	if err != nil {
		t.Fatal(err)
	}
	pr, err := st.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	checkLoyalty(t, st, ctx, eff, pr.Events)

	// Survives a restart (persisted in the JSON file).
	st.Close()
	again, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	if bal, _ := again.LoyaltyBalance(ctx, loyaltyPhone, 20); bal.Balance != 5000 {
		t.Fatalf("after reopen: %+v", bal)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresLoyaltyLedger(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE loyalty_entries`); err != nil {
		t.Fatal(err)
	}
	var cursor int64
	if err := st.pool.QueryRow(ctx, `SELECT COALESCE(MAX(seq), 0) FROM sync_log`).Scan(&cursor); err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", loyaltyBatch())
	if err != nil {
		t.Fatal(err)
	}
	pr, err := st.PullEvents(ctx, "k2", cursor, 100)
	if err != nil {
		t.Fatal(err)
	}
	checkLoyalty(t, st, ctx, eff, pr.Events)
	// Another shop never sees this shop's ledger.
	if bal, _ := st.LoyaltyBalance(WithShop(ctx, "other-shop"), loyaltyPhone, 20); bal.Balance != 0 {
		t.Fatalf("shop isolation: %+v", bal)
	}

	// Restore snapshot: every stored line once, in id order, shaped like the loyalty_entry payload, paged by keyset.
	var got []map[string]any
	cursor2 := ""
	for i := 0; i < 10; i++ {
		page, err := st.Snapshot(ctx, SectionLoyalty, 0, cursor2, 3)
		if err != nil {
			t.Fatal(err)
		}
		for _, raw := range page.Items {
			var m map[string]any
			if err := json.Unmarshal(raw, &m); err != nil {
				t.Fatal(err)
			}
			got = append(got, m)
		}
		if !page.More {
			break
		}
		cursor2 = page.NextCursor
	}
	var ids []string
	var sum float64
	for _, m := range got {
		ids = append(ids, m["id"].(string))
		sum += m["delta"].(float64)
		if m["phone"] != loyaltyPhone || m["kind"] == "" || m["created_at"] == "" {
			t.Fatalf("snapshot item shape: %v", m)
		}
	}
	if strings.Join(ids, ",") != "l1,l2,l3,l4" || sum != 5000 {
		t.Fatalf("snapshot ids = %v sum = %v", ids, sum)
	}
	if other, err := st.Snapshot(WithShop(ctx, "other-shop"), SectionLoyalty, 0, "", 50); err != nil || len(other.Items) != 0 {
		t.Fatalf("snapshot shop isolation: %v %+v", err, other)
	}
}
