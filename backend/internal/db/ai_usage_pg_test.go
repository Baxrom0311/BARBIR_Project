package db

import (
	"sync"
	"testing"
	"time"
)

func TestPostgresAIUsage(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE ai_usage`); err != nil {
		t.Fatal(err)
	}
	a, b := WithShop(ctx, "ai-shop-a"), WithShop(ctx, "ai-shop-b")
	now := time.Date(2026, 12, 19, 10, 0, 0, 0, time.UTC)
	if n, err := st.AIScansUsed(a, now); err != nil || n != 0 {
		t.Fatalf("empty: %d %v", n, err)
	}
	var wg sync.WaitGroup
	for i := 0; i < 20; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if _, err := st.AIRecordScan(a, now, 100, 10); err != nil {
				t.Error(err)
			}
		}()
	}
	wg.Wait()
	if n, _ := st.AIScansUsed(a, now); n != 20 {
		t.Fatalf("atomic increments: %d", n)
	}
	if n, _ := st.AIScansUsed(b, now); n != 0 {
		t.Fatalf("other shop: %d", n)
	}
	if n, _ := st.AIScansUsed(a, now.AddDate(0, 1, 0)); n != 0 {
		t.Fatalf("next month starts at zero: %d", n)
	}
	var p, c int64
	if err := st.pool.QueryRow(ctx, `SELECT prompt_tokens, completion_tokens FROM ai_usage WHERE shop_id='ai-shop-a'`).Scan(&p, &c); err != nil || p != 2000 || c != 200 {
		t.Fatalf("tokens %d %d %v", p, c, err)
	}
	// Month boundary uses shop time (UTC+5): 2026-12-31 20:00 UTC is already January in Tashkent.
	if m := AIMonth(time.Date(2026, 12, 31, 20, 0, 0, 0, time.UTC)); m.Format("2006-01-02") != "2027-01-01" {
		t.Fatalf("month %v", m)
	}
}
