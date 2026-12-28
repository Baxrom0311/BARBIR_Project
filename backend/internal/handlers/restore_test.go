package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// stubRestorer adds Snapshot to the JSON store so the HTTP layer can be tested without PostgreSQL.
type stubRestorer struct {
	*db.LocalStore
	gotKassa  int
	gotLimit  int
	gotCursor string
}

func (s *stubRestorer) Snapshot(_ context.Context, section string, kassa int, cursor string, limit int) (*db.SnapshotPage, error) {
	s.gotKassa, s.gotLimit, s.gotCursor = kassa, limit, cursor
	if cursor == "bad" {
		return nil, db.ErrInvalidCursor
	}
	return &db.SnapshotPage{Section: section, Items: []json.RawMessage{json.RawMessage(`{"id":"x"}`)}, NextCursor: "n1", More: true, ServerTime: "t"}, nil
}

func TestRestoreSnapshotEndpoint(t *testing.T) {
	local, err := db.OpenLocal(filepath.Join(t.TempDir(), "r.json"))
	if err != nil {
		t.Fatal(err)
	}
	stub := &stubRestorer{LocalStore: local}
	a := &API{Store: stub, SyncToken: "secret-token"}
	h := a.Routes()
	get := func(token, device, q string) (int, map[string]any) {
		rec := devReq(h, http.MethodGet, "/api/v1/restore/snapshot"+q, token, device, nil, nil)
		var m map[string]any
		_ = json.Unmarshal(rec.Body.Bytes(), &m)
		return rec.Code, m
	}

	if code, _ := get("", "k1", "?section=sales&kassa_no=1"); code != 401 {
		t.Fatalf("no token: %d", code)
	}
	if code, m := get("secret-token", "", "?section=sales&kassa_no=1"); code != 400 || m["error"] != "device_id_required" {
		t.Fatalf("no device: %d %v", code, m)
	}
	for q, want := range map[string]string{
		"?section=nope&kassa_no=1":                     "invalid_section",
		"?section=sales":                               "kassa_no_required",
		"?section=shifts":                              "kassa_no_required",
		"?section=sales&kassa_no=abc":                  "invalid_kassa_no",
		"?section=sales&kassa_no=1&limit=0":            "invalid_limit",
		"?section=sales&kassa_no=1&cursor=bad":         "invalid_cursor",
		"?section=customers&kassa_no=1000":             "invalid_kassa_no",
		"?section=products&limit=notanumber":           "invalid_limit",
		"?section=sales&kassa_no=1&limit=5&cursor=bad": "invalid_cursor",
	} {
		if code, m := get("secret-token", "k1", q); code != 400 || m["error"] != want {
			t.Fatalf("%s: %d %v, want %s", q, code, m, want)
		}
	}
	code, m := get("secret-token", "k1", "?section=sales&kassa_no=2&limit=900&cursor=abc")
	if code != 200 || m["section"] != "sales" || m["more"] != true || m["next_cursor"] != "n1" || len(m["items"].([]any)) != 1 {
		t.Fatalf("ok page: %d %v", code, m)
	}
	if stub.gotKassa != 2 || stub.gotLimit != 900 || stub.gotCursor != "abc" {
		t.Fatalf("params not passed: %+v", stub)
	}
	// Products need no kassa_no.
	if code, _ := get("secret-token", "k1", "?section=products"); code != 200 {
		t.Fatalf("products: %d", code)
	}
	// The loyalty ledger is a shop-wide section (no kassa_no).
	if code, m := get("secret-token", "k1", "?section=loyalty"); code != 200 || m["section"] != "loyalty" {
		t.Fatalf("loyalty: %d %v", code, m)
	}

	// Bootstrap sections of a new kassa are shop-wide (no kassa_no).
	for _, sec := range []string{"stock", "variants", "discount_rules", "price_lists", "modules", "staff"} {
		if code, m := get("secret-token", "k1", "?section="+sec); code != 200 || m["section"] != sec {
			t.Fatalf("%s: %d %v", sec, code, m)
		}
	}
	// Staff carries PIN hashes: kassas only, never a phone.
	for _, phone := range []string{"mob-abc", "baribiz-mob-1"} {
		if code, m := get("secret-token", phone, "?section=staff"); code != http.StatusForbidden || m["error"] != "kassa_only_section" {
			t.Fatalf("staff for phone %s: %d %v", phone, code, m)
		}
	}

	// The plain JSON store has no structured state.
	plain := &API{Store: local, SyncToken: "secret-token"}
	rec := devReq(plain.Routes(), http.MethodGet, "/api/v1/restore/snapshot?section=sales&kassa_no=1", "secret-token", "k1", nil, nil)
	if rec.Code != http.StatusNotImplemented {
		t.Fatalf("local store: %d %s", rec.Code, rec.Body)
	}
}
