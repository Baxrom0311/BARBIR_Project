package telegram

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestBonusText(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "b.json"))
	if err != nil {
		t.Fatal(err)
	}
	b := &Bot{store: store}
	ctx := context.Background()
	if _, err := store.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		{ID: "e1", EventType: "loyalty_entry", Payload: json.RawMessage(`{"id":"l1","phone":"901234567","delta":5000,"sale_id":"s1","kind":"earn","created_at":"2026-12-25T10:00:00Z"}`)},
		{ID: "e2", EventType: "loyalty_entry", Payload: json.RawMessage(`{"id":"l2","phone":"901234567","delta":-1500,"sale_id":"s2","kind":"spend","created_at":"2026-12-26T10:00:00Z"}`)},
	}); err != nil {
		t.Fatal(err)
	}
	got := b.bonusText(ctx, "90 123 45 67")
	for _, want := range []string{"+998 90 123 45 67", "Qoldiq: 3 500 so'm", "2026-12-26 -1 500 so'm (sarflandi)", "2026-12-25 +5 000 so'm (yig'ildi)"} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
	if got := b.bonusText(ctx, ""); !strings.Contains(got, "/bonus 90 123 45 67") {
		t.Errorf("usage: %s", got)
	}
	if got := b.bonusText(ctx, "12"); !strings.Contains(got, "noto'g'ri") {
		t.Errorf("bad phone: %s", got)
	}
	if got := b.bonusText(ctx, "911234567"); !strings.Contains(got, "Qoldiq: 0 so'm") || !strings.Contains(got, "yo'q") {
		t.Errorf("unknown phone: %s", got)
	}
}
