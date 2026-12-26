package db

import (
	"context"
	"crypto/sha256"
	"errors"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database (private schema).
func TestPostgresWebSessions(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "db_web_sessions"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()

	accA, err := st.CreateAccountWithShop(ctx, "+998901110001", "h", "shop-a", "A")
	if err != nil {
		t.Fatal(err)
	}
	accB, err := st.CreateAccountWithShop(ctx, "+998901110002", "h", "shop-b", "B")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC().Truncate(time.Second)
	hashOf := func(s string) []byte { h := sha256.Sum256([]byte(s)); return h[:] }
	mk := func(acc Account, tok string, at time.Time) WebSession {
		s, err := st.CreateWebSession(ctx, WebSession{AccountID: acc.ID, CreatedAt: at, ExpiresAt: at.Add(7 * 24 * time.Hour), IPMasked: "1.2.x.x", UAShort: "UA"}, hashOf(tok))
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	s1 := mk(accA, "tok-1", now)
	got, hash, err := st.LookupWebSession(ctx, hashOf("tok-1"))
	if err != nil || got.ID != s1.ID || got.Phone != "+998901110001" || got.Revoked || !ConstantTimeHashEqual(hash, hashOf("tok-1")) {
		t.Fatalf("lookup: %v %+v", err, got)
	}
	if _, _, err := st.LookupWebSession(ctx, hashOf("nope")); !errors.Is(err, ErrWebSessionNotFound) {
		t.Fatalf("unknown: %v", err)
	}
	// extend
	if err := st.ExtendWebSession(ctx, s1.ID, now.Add(2*time.Hour), now.Add(9*24*time.Hour)); err != nil {
		t.Fatal(err)
	}
	got, _, _ = st.LookupWebSession(ctx, hashOf("tok-1"))
	if !got.ExpiresAt.Equal(now.Add(9 * 24 * time.Hour)) {
		t.Fatalf("extend: %+v", got)
	}
	// tenant isolation
	sb := mk(accB, "tok-b", now)
	if ok, _ := st.RevokeWebSession(ctx, accA.ID, sb.ID, now); ok {
		t.Fatal("account A revoked B's session")
	}
	if l, _ := st.ListWebSessions(ctx, accB.ID, now); len(l) != 1 {
		t.Fatalf("B list: %+v", l)
	}
	if ok, err := st.RevokeWebSession(ctx, accA.ID, "not-a-uuid", now); ok || err != nil {
		t.Fatalf("garbage id: %v %v", ok, err)
	}
	if ok, _ := st.RevokeWebSession(ctx, accA.ID, s1.ID, now); !ok {
		t.Fatal("own revoke failed")
	}
	if l, _ := st.ListWebSessions(ctx, accA.ID, now); len(l) != 0 {
		t.Fatalf("revoked session listed: %+v", l)
	}
	// expired sessions are not listed
	mk(accA, "tok-exp", now.Add(-8*24*time.Hour))
	if l, _ := st.ListWebSessions(ctx, accA.ID, now); len(l) != 0 {
		t.Fatalf("expired listed: %+v", l)
	}
	// cap per account: the oldest are revoked
	for i := 0; i < MaxWebSessionsPerAccount+3; i++ {
		mk(accB, "cap-"+string(rune('a'+i)), now.Add(time.Duration(i+1)*time.Second))
	}
	if l, _ := st.ListWebSessions(ctx, accB.ID, now.Add(time.Minute)); len(l) != MaxWebSessionsPerAccount {
		t.Fatalf("cap: %d sessions", len(l))
	}
	// purge: expired a day ago and revoked a day ago go, live ones stay
	n, err := st.PurgeWebSessions(ctx, now.Add(time.Second))
	if err != nil || n < 2 {
		t.Fatalf("purge: %d %v", n, err)
	}
	if _, _, err := st.LookupWebSession(ctx, hashOf("tok-exp")); !errors.Is(err, ErrWebSessionNotFound) {
		t.Fatalf("expired survived purge: %v", err)
	}
	if _, _, err := st.LookupWebSession(ctx, hashOf("cap-z")); err != nil && !errors.Is(err, ErrWebSessionNotFound) {
		t.Fatal(err)
	}
	if _, _, err := st.LookupWebSession(ctx, hashOf("cap-"+string(rune('a'+MaxWebSessionsPerAccount+2)))); err != nil {
		t.Fatalf("live session purged: %v", err)
	}
	// account deletion cascades
	if _, err := st.pool.Exec(ctx, `DELETE FROM accounts WHERE id = $1::uuid`, accB.ID); err != nil {
		t.Fatal(err)
	}
	if _, _, err := st.LookupWebSession(ctx, hashOf("tok-b")); !errors.Is(err, ErrWebSessionNotFound) {
		t.Fatalf("cascade: %v", err)
	}
	// shop counters
	if c, err := st.CountAccountShopsSince(ctx, accA.ID, now.Add(-time.Hour)); err != nil || c != 0 {
		t.Fatalf("first shop must not count: %d %v", c, err)
	}
	if err := st.LinkShop(ctx, accA.ID, "shop-a2", "A2"); err != nil {
		t.Fatal(err)
	}
	if c, _ := st.CountAccountShopsSince(ctx, accA.ID, now.Add(-time.Hour)); c != 1 {
		t.Fatalf("second shop: %d", c)
	}
	if c, _ := st.CountAccountShopsSince(ctx, accA.ID, now.Add(time.Hour)); c != 0 {
		t.Fatalf("future window: %d", c)
	}
	if n, err := st.ShopDeviceCount(ctx, "shop-a"); err != nil || n != 0 {
		t.Fatalf("device count: %d %v", n, err)
	}
}
