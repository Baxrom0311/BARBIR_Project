package handlers

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/adminauth"
	"github.com/Vafoyev/baribr-backend/internal/billing"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Vendor admin panel end to end on the real PostgreSQL store (migration 036): login, TOTP enrolment and replay
// protection, session cookie rules, CSRF, roles, audit, tenant list / card / patch and admin management. Runs only
// when BARIBR_TEST_DATABASE_URL is set; uses its own schema.

type adminTestEnv struct {
	t     *testing.T
	a     *API
	h     http.Handler
	mu    sync.Mutex
	clock time.Time
}

func (e *adminTestEnv) now() time.Time {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.clock
}

func (e *adminTestEnv) advance(d time.Duration) {
	e.mu.Lock()
	e.clock = e.clock.Add(d)
	e.mu.Unlock()
}

// do sends a request as the admin panel would (same-origin Origin, JSON body). hdr overrides headers; an empty
// value removes one. remote sets the client address.
func (e *adminTestEnv) do(method, path string, body any, cookie string, hdr map[string]string) *httptest.ResponseRecorder {
	var rd *bytes.Reader
	if body != nil {
		raw, _ := json.Marshal(body)
		rd = bytes.NewReader(raw)
	} else {
		rd = bytes.NewReader(nil)
	}
	req := httptest.NewRequest(method, path, rd)
	req.RemoteAddr = "192.0.2.10:1234"
	req.Header.Set("Origin", "http://example.com") // httptest's default Host is example.com: same origin
	req.Header.Set("Content-Type", "application/json")
	for k, v := range hdr {
		if k == "remote" {
			req.RemoteAddr = v
			continue
		}
		if v == "" {
			req.Header.Del(k)
		} else {
			req.Header.Set(k, v)
		}
	}
	if cookie != "" {
		req.AddCookie(&http.Cookie{Name: adminCookie, Value: cookie})
	}
	rec := httptest.NewRecorder()
	e.h.ServeHTTP(rec, req)
	return rec
}

func adminCookieOf(t *testing.T, rec *httptest.ResponseRecorder) string {
	t.Helper()
	for _, c := range rec.Result().Cookies() {
		if c.Name == adminCookie && c.MaxAge > 0 {
			if !c.HttpOnly || !c.Secure || c.SameSite != http.SameSiteStrictMode || c.Path != adminCookiePath {
				t.Fatalf("admin cookie attributes: %+v", c)
			}
			return c.Value
		}
	}
	t.Fatalf("no admin cookie in %d %s", rec.Code, rec.Body)
	return ""
}

func adminErrOf(rec *httptest.ResponseRecorder) string {
	var b struct {
		Error string `json:"error"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &b)
	return b.Error
}

func expectAdmin(t *testing.T, rec *httptest.ResponseRecorder, code int, errCode string, what string) {
	t.Helper()
	if rec.Code != code || (errCode != "" && adminErrOf(rec) != errCode) {
		t.Fatalf("%s: got %d %s, want %d %s", what, rec.Code, rec.Body, code, errCode)
	}
}

func TestPostgresAdminPanel(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	root, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	const schema = "h_admin_panel_e2e"
	_, _ = root.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := root.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = root.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	pool := st.Pool()

	token := strings.Repeat("T", 40)
	box, err := adminauth.NewSecretBox("test-totp-key")
	if err != nil {
		t.Fatal(err)
	}
	e := &adminTestEnv{t: t, clock: time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)}
	e.a = &API{Store: st, LicenseAdminToken: token, AdminTOTPBox: box, shopCheckTTL: -1}
	e.a.adminNow = e.now
	e.h = e.a.Routes()

	hash, err := accounts.HashPassword("owner-password-123")
	if err != nil {
		t.Fatal(err)
	}
	owner, err := st.CreateAdminUser(ctx, db.AdminUser{Email: " Owner@Example.UZ ", Name: "Ega", Role: db.AdminRoleOwner, PasswordHash: hash})
	if err != nil || owner.Email != "owner@example.uz" {
		t.Fatalf("create owner: %+v %v", owner, err)
	}
	if _, err := st.CreateAdminUser(ctx, db.AdminUser{Email: "OWNER@example.uz", Role: db.AdminRoleOwner, PasswordHash: hash}); err != db.ErrAdminEmailTaken {
		t.Fatalf("duplicate email (other case): %v", err)
	}

	// ---- login, TOTP enrolment ----
	login := func(email, password, code string) *httptest.ResponseRecorder {
		return e.do("POST", "/api/v1/admin/auth/login", map[string]string{"email": email, "password": password, "totp_code": code}, "", nil)
	}
	expectAdmin(t, login("owner@example.uz", "wrong-password-xx", ""), 401, "invalid_credentials", "wrong password")
	expectAdmin(t, login("nobody@example.uz", "owner-password-123", ""), 401, "invalid_credentials", "unknown email")
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/login", map[string]string{"email": "owner@example.uz", "password": "owner-password-123"}, "",
		map[string]string{"Origin": "https://evil.example"}), 403, "bad_origin", "login from a foreign origin")
	rec := login("OWNER@example.uz", "owner-password-123", "")
	expectAdmin(t, rec, 200, "", "first login (no TOTP yet)")
	cookie := adminCookieOf(t, rec)
	sum := sha256.Sum256([]byte(cookie))
	var n int
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_sessions WHERE token_hash = $1`, sum[:]).Scan(&n); err != nil || n != 1 {
		t.Fatalf("session stored by hash: n=%d err=%v", n, err)
	}

	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, cookie, nil), 403, "totp_setup_required", "tenants before TOTP")
	rec = e.do("GET", "/api/v1/admin/auth/me", nil, cookie, nil)
	expectAdmin(t, rec, 200, "", "me before TOTP")
	var me adminMeJSON
	_ = json.Unmarshal(rec.Body.Bytes(), &me)
	if me.Email != "owner@example.uz" || me.Role != "owner" || me.TOTPEnabled || !me.TOTPRequired {
		t.Fatalf("me: %+v", me)
	}
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/totp/verify", map[string]string{"code": "123456"}, cookie, nil), 409, "totp_not_started", "verify before setup")

	rec = e.do("POST", "/api/v1/admin/auth/totp/setup", map[string]any{}, cookie, nil)
	expectAdmin(t, rec, 200, "", "totp setup")
	var setup struct {
		Secret string `json:"secret"`
		URL    string `json:"otpauth_url"`
		QR     string `json:"qr_png_base64"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &setup)
	if setup.Secret == "" || !strings.HasPrefix(setup.URL, "otpauth://totp/") || setup.QR == "" {
		t.Fatalf("setup answer: %s", rec.Body)
	}
	var stored string
	if err := pool.QueryRow(ctx, `SELECT totp_secret FROM admin_users WHERE id = $1::uuid`, owner.ID).Scan(&stored); err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(stored, "v1:") || strings.Contains(stored, setup.Secret) {
		t.Fatalf("totp secret not sealed at rest: %q", stored)
	}
	key, err := adminauth.DecodeSecret(setup.Secret)
	if err != nil {
		t.Fatal(err)
	}
	wrong := adminauth.Code(key, e.now().Add(-time.Hour))
	if wrong == adminauth.Code(key, e.now()) {
		wrong = "000000"
	}
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/totp/verify", map[string]string{"code": wrong}, cookie, nil), 401, "invalid_totp", "verify wrong code")
	code1 := adminauth.Code(key, e.now())
	rec = e.do("POST", "/api/v1/admin/auth/totp/verify", map[string]string{"code": code1}, cookie, nil)
	expectAdmin(t, rec, 200, "", "verify")
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/totp/setup", map[string]any{}, cookie, nil), 409, "totp_already_enabled", "setup again")
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, cookie, nil), 200, "", "tenants after TOTP")

	// logout ends the session; the next login needs a fresh, unused code
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/logout", map[string]any{}, cookie, nil), 200, "", "logout")
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, cookie, nil), 401, "not_logged_in", "tenants after logout")
	expectAdmin(t, login("owner@example.uz", "owner-password-123", ""), 401, "totp_required", "login without code")
	expectAdmin(t, login("owner@example.uz", "owner-password-123", code1), 401, "invalid_totp", "replayed enrolment code")
	expectAdmin(t, login("owner@example.uz", "wrong-password-xx", code1), 401, "invalid_credentials", "wrong password with code")
	e.advance(adminauth.Period * time.Second)
	code2 := adminauth.Code(key, e.now())
	rec = login("owner@example.uz", "owner-password-123", code2)
	expectAdmin(t, rec, 200, "", "login with code")
	ownerCookie := adminCookieOf(t, rec)
	expectAdmin(t, login("owner@example.uz", "owner-password-123", code2), 401, "invalid_totp", "replayed login code")

	// ---- tenants ----
	if _, err := pool.Exec(ctx, `INSERT INTO tenants (id, name, status, plan_code) VALUES ('lic-adm-a', 'Cola Market', 'active', 'dokon')`); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `INSERT INTO devices (shop_id, device_id, kassa_no, app_version, first_seen, last_seen)
		VALUES ('trial-adm-b', 'kassa-b1', 1, 'v1.2.0', NOW(), NOW())`); err != nil {
		t.Fatal(err)
	}
	type tenantsAnswer struct {
		Tenants []db.TenantRow `json:"tenants"`
		Plans   []db.Plan      `json:"plans"`
	}
	list := func(query string) tenantsAnswer {
		t.Helper()
		rec := e.do("GET", "/api/v1/admin/tenants"+query, nil, ownerCookie, nil)
		expectAdmin(t, rec, 200, "", "tenants"+query)
		var out tenantsAnswer
		if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil {
			t.Fatal(err)
		}
		return out
	}
	byID := func(rows []db.TenantRow) map[string]db.TenantRow {
		m := map[string]db.TenantRow{}
		for _, r := range rows {
			m[r.ShopID] = r
		}
		return m
	}
	all := list("")
	got := byID(all.Tenants)
	if a := got["lic-adm-a"]; !a.Registered || a.PlanCode != "dokon" || a.Name != "Cola Market" {
		t.Fatalf("registered tenant: %+v", a)
	}
	if b := got["trial-adm-b"]; b.Registered || b.Status != "trial" || b.Devices != 1 || b.LastSeen == nil {
		t.Fatalf("device-only shop must be listed: %+v", b)
	}
	if len(all.Plans) == 0 {
		t.Fatal("plans missing")
	}
	if q := byID(list("?q=cola").Tenants); len(q) != 1 || q["lic-adm-a"].ShopID == "" {
		t.Fatalf("search: %+v", q)
	}
	if q := byID(list("?q=%25").Tenants); len(q) != 0 {
		t.Fatalf("wildcard must be literal: %+v", q)
	}
	if q := byID(list("?status=trial").Tenants); len(q) != 1 || q["trial-adm-b"].ShopID == "" {
		t.Fatalf("status filter: %+v", q)
	}
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants?status=bogus", nil, ownerCookie, nil), 400, "invalid_status", "bad status filter")
	rec = e.do("GET", "/api/v1/admin/tenants/trial-adm-b", nil, ownerCookie, nil)
	expectAdmin(t, rec, 200, "", "tenant card")
	var card struct {
		Tenant  db.TenantRow      `json:"tenant"`
		Devices []json.RawMessage `json:"devices"`
		Audit   []db.AuditEntry   `json:"audit"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &card)
	if card.Tenant.ShopID != "trial-adm-b" || len(card.Devices) != 1 || !strings.Contains(string(card.Devices[0]), "kassa-b1") {
		t.Fatalf("card: %s", rec.Body)
	}
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants/no-such-shop", nil, ownerCookie, nil), 404, "tenant_not_found", "unknown tenant")

	// CSRF rules on cookie requests that change state
	patch := map[string]any{"status": "active", "notes": "Qo'ng'iroq qilindi"}
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", patch, ownerCookie, map[string]string{"Origin": ""}), 403, "bad_origin", "no origin")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", patch, ownerCookie, map[string]string{"Origin": "https://evil.example"}), 403, "bad_origin", "foreign origin")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", patch, ownerCookie, map[string]string{"Content-Type": "text/plain"}), 415, "unsupported_media_type", "not json")
	rec = e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", patch, ownerCookie, nil)
	expectAdmin(t, rec, 200, "", "patch tenant")
	var patched struct {
		Tenant db.TenantRow `json:"tenant"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &patched)
	if !patched.Tenant.Registered || patched.Tenant.Status != "active" || patched.Tenant.Notes != "Qo'ng'iroq qilindi" {
		t.Fatalf("patched: %+v", patched.Tenant)
	}
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE action = 'tenant.update' AND tenant_id = 'trial-adm-b' AND actor = 'admin:owner@example.uz'`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("tenant.update audit entries: %d %v", n, err)
	}
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", map[string]any{"plan_code": "nope"}, ownerCookie, nil), 400, "unknown_plan", "unknown plan")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", map[string]any{"status": "bogus"}, ownerCookie, nil), 400, "invalid_status", "bad status")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/trial-adm-b", map[string]any{}, ownerCookie, nil), 400, "nothing_to_change", "empty patch")

	// ---- admin accounts and roles ----
	expectAdmin(t, e.do("POST", "/api/v1/admin/users", map[string]any{"email": "sup@example.uz", "role": "support", "password": "short"}, ownerCookie, nil), 400, "invalid_password", "short password")
	expectAdmin(t, e.do("POST", "/api/v1/admin/users", map[string]any{"email": "sup@example.uz", "role": "god", "password": "support-password-1"}, ownerCookie, nil), 400, "invalid_role", "bad role")
	expectAdmin(t, e.do("POST", "/api/v1/admin/users", map[string]any{"email": "sup@example.uz", "name": "Yordam", "role": "support", "password": "support-password-1"}, ownerCookie, nil), 201, "", "create support")
	rec = e.do("POST", "/api/v1/admin/users", map[string]any{"email": "ro@example.uz", "role": "readonly", "password": "readonly-password-1"}, ownerCookie, nil)
	expectAdmin(t, rec, 201, "", "create readonly")
	var ro db.AdminUser
	_ = json.Unmarshal(rec.Body.Bytes(), &ro)
	if strings.Contains(rec.Body.String(), "argon2") || strings.Contains(rec.Body.String(), "password") {
		t.Fatalf("admin JSON leaks the hash: %s", rec.Body)
	}
	expectAdmin(t, e.do("POST", "/api/v1/admin/users", map[string]any{"email": "RO@example.uz", "role": "readonly", "password": "readonly-password-1"}, ownerCookie, nil), 409, "admin_email_taken", "duplicate admin")

	e.a.AdminAllowNoTOTP = true // the role checks below do not need TOTP enrolment again
	rec = login("sup@example.uz", "support-password-1", "")
	expectAdmin(t, rec, 200, "", "support login")
	supCookie := adminCookieOf(t, rec)
	rec = login("ro@example.uz", "readonly-password-1", "")
	expectAdmin(t, rec, 200, "", "readonly login")
	roCookie := adminCookieOf(t, rec)

	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, roCookie, nil), 200, "", "readonly reads")
	expectAdmin(t, e.do("GET", "/api/v1/admin/fleet", nil, roCookie, nil), 200, "", "readonly fleet")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/lic-adm-a", map[string]any{"notes": "x"}, roCookie, nil), 403, "forbidden_role", "readonly patch")
	expectAdmin(t, e.do("POST", "/api/v1/admin/alerts/1/ack", map[string]any{}, roCookie, nil), 403, "forbidden_role", "readonly ack")
	expectAdmin(t, e.do("GET", "/api/v1/admin/users", nil, roCookie, nil), 403, "forbidden_role", "readonly admins list")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/tenants/lic-adm-a", map[string]any{"notes": "support note"}, supCookie, nil), 200, "", "support patch")
	expectAdmin(t, e.do("GET", "/api/v1/admin/users", nil, supCookie, nil), 403, "forbidden_role", "support admins list")
	expectAdmin(t, e.do("POST", "/api/v1/admin/users", map[string]any{"email": "x@example.uz", "role": "owner", "password": "xxxxxxxxxxxxxxx"}, supCookie, nil), 403, "forbidden_role", "support creates admin")
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE action = 'tenant.update' AND tenant_id = 'lic-adm-a' AND actor = 'admin:sup@example.uz'`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("support audit: %d %v", n, err)
	}

	// LICENSE_ADMIN_TOKEN keeps working (acts as owner) and is audited too, even when the call fails
	expectAdmin(t, authedReq(e.h, "POST", "/api/v1/admin/alerts/999999/ack", token, []byte(`{}`)), 404, "alert_not_found", "token ack")
	var status string
	if err := pool.QueryRow(ctx, `SELECT details->>'status' FROM admin_audit_log WHERE action = 'alert.ack' AND actor = 'token' ORDER BY id DESC LIMIT 1`).Scan(&status); err != nil || status != "404" {
		t.Fatalf("token audit: %q %v", status, err)
	}
	expectAdmin(t, authedReq(e.h, "GET", "/api/v1/admin/tenants", token, nil), 200, "", "token tenants")
	expectAdmin(t, authedReq(e.h, "GET", "/api/v1/admin/tenants", "bd1.not-an-admin.token", nil), 401, "unauthorized", "shop-like token")
	// An Authorization header is always a token request: a cookie cannot rescue a wrong token.
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, ownerCookie, map[string]string{"Authorization": "Bearer wrong"}), 401, "unauthorized", "cookie plus wrong bearer")

	// owner management rules
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/users/"+owner.ID, map[string]any{"disabled": true}, ownerCookie, nil), 400, "cannot_disable_self", "disable self")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/users/"+owner.ID, map[string]any{"role": "support"}, ownerCookie, nil), 409, "last_owner", "demote last owner")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/users/"+ro.ID, map[string]any{"disabled": true}, ownerCookie, nil), 200, "", "disable readonly")
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, roCookie, nil), 401, "not_logged_in", "disabled admin's session")
	expectAdmin(t, login("ro@example.uz", "readonly-password-1", ""), 401, "invalid_credentials", "disabled admin login")
	expectAdmin(t, e.do("PATCH", "/api/v1/admin/users/00000000-0000-0000-0000-000000000000", map[string]any{"disabled": true}, ownerCookie, nil), 404, "admin_not_found", "unknown admin")
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE action = 'admin_user.update' AND details->>'admin_id' = $1`, ro.ID).Scan(&n); err != nil || n != 1 {
		t.Fatalf("admin update audit: %d %v", n, err)
	}

	// audit API
	rec = e.do("GET", "/api/v1/admin/audit?tenant=trial-adm-b", nil, ownerCookie, nil)
	expectAdmin(t, rec, 200, "", "audit by tenant")
	var aud struct {
		Entries []db.AuditEntry `json:"entries"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &aud)
	// one applied change (written with the change, with "changes") + three refused patches (written by the gate
	// with their 400 status); the CSRF refusals never reached the handler and are not audited
	withChanges := 0
	for _, en := range aud.Entries {
		if en.Action != "tenant.update" || en.TenantID != "trial-adm-b" {
			t.Fatalf("tenant audit entry: %+v", en)
		}
		if strings.Contains(string(en.Details), `"changes"`) {
			withChanges++
		}
	}
	if len(aud.Entries) != 4 || withChanges != 1 {
		t.Fatalf("tenant audit: %s", rec.Body)
	}
	rec = e.do("GET", "/api/v1/admin/audit?limit=500", nil, ownerCookie, nil)
	expectAdmin(t, rec, 200, "", "audit")
	actions := map[string]bool{}
	_ = json.Unmarshal(rec.Body.Bytes(), &aud)
	for _, en := range aud.Entries {
		actions[en.Action] = true
		if strings.Contains(string(en.Details), "password-1") || strings.Contains(string(en.Details), cookie) {
			t.Fatalf("secret in audit details: %s", en.Details)
		}
	}
	for _, want := range []string{"admin.login", "admin.logout", "admin.totp_setup", "admin.totp_enabled", "admin_user.create", "admin_user.update", "tenant.update", "alert.ack"} {
		if !actions[want] {
			t.Errorf("audit action %s missing (have %v)", want, actions)
		}
	}
	if _, err := pool.Exec(ctx, `DELETE FROM admin_audit_log`); err == nil {
		t.Fatal("admin_audit_log must stay append-only")
	}

	// billing admin actions record the real admin, not a shared "admin-token" name
	e.a.Billing = billing.NewService(pool, billing.Config{GraceDays: 14, TrialPlan: "dokon"}, nil)
	expectAdmin(t, e.do("POST", "/api/v1/admin/billing/shops/bill-adm-c/trial", map[string]any{"days": 7}, ownerCookie, nil), 200, "", "billing trial (session)")
	expectAdmin(t, e.do("POST", "/api/v1/admin/billing/shops/bill-adm-c/trial", map[string]any{"days": 3}, "",
		map[string]string{"Authorization": "Bearer " + token}), 200, "", "billing trial (token)")
	var actors []string
	rows, err := pool.Query(ctx, `SELECT actor FROM billing_events WHERE tenant_id = 'bill-adm-c' ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var a string
		if err := rows.Scan(&a); err != nil {
			t.Fatal(err)
		}
		actors = append(actors, a)
	}
	rows.Close()
	if len(actors) != 2 || actors[0] != "admin:owner@example.uz" || actors[1] != "token" {
		t.Fatalf("billing_events actors: %v", actors)
	}
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE tenant_id = 'bill-adm-c' AND actor = 'admin-token'`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("hardcoded admin-token actor in audit: %d %v", n, err)
	}

	// idle sessions die after 2 hours
	e.advance(3 * time.Hour)
	expectAdmin(t, e.do("GET", "/api/v1/admin/tenants", nil, supCookie, nil), 401, "not_logged_in", "idle session")

	// failed logins are limited per email (from many addresses)
	for i := 0; i < adminLoginPerMail; i++ {
		rec := e.do("POST", "/api/v1/admin/auth/login", map[string]string{"email": "limit@example.uz", "password": "nope-nope-nope"}, "",
			map[string]string{"remote": "198.51.100." + string(rune('1'+i%9)) + ":1"})
		expectAdmin(t, rec, 401, "invalid_credentials", "limited login")
	}
	expectAdmin(t, e.do("POST", "/api/v1/admin/auth/login", map[string]string{"email": "limit@example.uz", "password": "nope-nope-nope"}, "",
		map[string]string{"remote": "203.0.113.9:1"}), 429, "too_many_attempts", "login limit per email")
}
