package handlers

import (
	"context"
	"net/http"
	"os"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// End-to-end sessions on the real PostgreSQL store. Runs only when BARIBR_TEST_DATABASE_URL is set.
func TestPostgresSessionsEndToEnd(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	// Private schema: other packages' PostgreSQL tests TRUNCATE shared tables while `go test ./...` runs in parallel.
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "h_sessions_e2e"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	a, _ := licAPI(t, "")
	a.Store = st
	a.PublicBaseURL = "https://sync.example"
	a.shopCheckTTL = -1
	h := a.Routes()

	legacy, shop := newTrialToken(t, h, "pg1")
	if rec := post(h, "/api/v1/auth/register", legacy, map[string]any{"phone": "+998901234567", "password": "secret-pass", "store_name": "PG"}); rec.Code != 200 {
		t.Fatalf("register: %d %s", rec.Code, rec.Body)
	}
	tok := loginSession(t, h, "+998901234567", map[string]any{"device_id": "pg-device-1", "device_name": "PG Kassa", "kind": "pos"})
	if !strings.HasPrefix(tok, "bd1.") {
		t.Fatalf("token: %q", tok)
	}
	if got, ok := a.authenticate(tok); !ok || got != shop {
		t.Fatalf("session maps to %q %v, want %q", got, ok, shop)
	}
	l := listSessions(t, h, tok)
	if len(l.Sessions) != 1 || !l.Sessions[0].Current || l.Sessions[0].DeviceName != "PG Kassa" {
		t.Fatalf("list: %+v", l)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", legacy, nil); rec.Code != 200 {
		t.Fatalf("legacy token: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/logout", tok, nil); rec.Code != 200 {
		t.Fatalf("logout: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", tok, nil); rec.Code != 401 || errCode(rec) != "session_revoked" {
		t.Fatalf("after logout: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/sessions/nope", legacy, nil); rec.Code != 404 && rec.Code != 405 {
		t.Fatalf("garbage: %d", rec.Code)
	}
}
