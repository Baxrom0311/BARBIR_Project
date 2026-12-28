package handlers

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

func TestStoreShopContextMissingAnswers500WithCode(t *testing.T) {
	rec := httptest.NewRecorder()
	writeStoreError(rec, fmt.Errorf("list: %w", db.ErrShopContextMissing), "internal server error")
	if rec.Code != http.StatusInternalServerError || errCode(rec) != "shop_context_missing" {
		t.Fatalf("got %d %s", rec.Code, rec.Body)
	}
	rec = httptest.NewRecorder()
	writeStoreError(rec, db.ErrBusy, "internal server error")
	if rec.Code != http.StatusServiceUnavailable || errCode(rec) != "busy" {
		t.Fatalf("busy: %d %s", rec.Code, rec.Body)
	}
}

// A request without a shop never receives the global SYNC_TOKEN (no fallback to the original shop).
func TestPairingWithoutShopNeverHandsOutGlobalToken(t *testing.T) {
	a := &API{SyncToken: "global-sync-token-0123456789", PublicBaseURL: "https://sync.example"}
	if tok := a.pairingToken(""); tok != "" {
		t.Fatalf("no shop: %q", tok)
	}
	if !a.pairingUnavailable("") {
		t.Fatal("no shop must be unavailable")
	}
	req := httptest.NewRequest(http.MethodGet, "/api/v1/pairing", nil).WithContext(context.Background())
	rec := httptest.NewRecorder()
	a.handlePairingJSON(rec, req)
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("unscoped pairing: %d %s", rec.Code, rec.Body)
	}
	if a.pairingToken(db.DefaultShop) != a.SyncToken {
		t.Fatal("the original shop keeps its global token")
	}
}
