package handlers

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// Admin gate and panel routes without PostgreSQL (the PostgreSQL flow is in admin_pg_test.go).

func TestAdminPanelRoutesWithoutPostgres(t *testing.T) {
	good := strings.Repeat("Q", MinAdminTokenLen)
	h := (&API{LicenseAdminToken: good}).Routes()
	for _, p := range [][2]string{
		{"GET", "/api/v1/admin/tenants"},
		{"GET", "/api/v1/admin/tenants/lic-x"},
		{"PATCH", "/api/v1/admin/tenants/lic-x"},
		{"GET", "/api/v1/admin/audit"},
		{"GET", "/api/v1/admin/users"},
		{"POST", "/api/v1/admin/users"},
		{"PATCH", "/api/v1/admin/users/00000000-0000-0000-0000-000000000000"},
	} {
		if rec := authedReq(h, p[0], p[1], "wrong", []byte(`{}`)); rec.Code != 401 {
			t.Fatalf("%s %s wrong token: %d", p[0], p[1], rec.Code)
		}
		rec := authedReq(h, p[0], p[1], good, []byte(`{"status":"active","email":"a@b.uz","role":"owner","password":"xxxxxxxxxxxxxxxx"}`))
		if rec.Code != 501 || !strings.Contains(rec.Body.String(), "admin_requires_postgresql") {
			t.Fatalf("%s %s without PostgreSQL: %d %s", p[0], p[1], rec.Code, rec.Body)
		}
	}
	// The token stays the only way in while it is short / missing and no cookie is sent.
	off := (&API{}).Routes()
	if rec := authedReq(off, "GET", "/api/v1/admin/tenants", good, nil); rec.Code != 503 {
		t.Fatalf("admin disabled: %d", rec.Code)
	}
	// Sign-in endpoints need PostgreSQL; logout is always 200 and clears the cookie.
	req := httptest.NewRequest("POST", "/api/v1/admin/auth/login", strings.NewReader(`{"email":"a@b.uz","password":"x"}`))
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 501 {
		t.Fatalf("login without PostgreSQL: %d", rec.Code)
	}
	req = httptest.NewRequest("POST", "/api/v1/admin/auth/logout", strings.NewReader(`{}`))
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 200 || !strings.Contains(rec.Header().Get("Set-Cookie"), adminCookie+"=;") {
		t.Fatalf("logout: %d %q", rec.Code, rec.Header().Get("Set-Cookie"))
	}
	// A session cookie without PostgreSQL behind it is refused, not mistaken for the token.
	req = httptest.NewRequest("GET", "/api/v1/admin/fleet", nil)
	req.AddCookie(&http.Cookie{Name: adminCookie, Value: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"})
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 501 {
		t.Fatalf("cookie without PostgreSQL: %d %s", rec.Code, rec.Body)
	}
	req = httptest.NewRequest("GET", "/api/v1/admin/auth/me", nil)
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 501 {
		t.Fatalf("me without PostgreSQL: %d", rec.Code)
	}
}

func TestAdminRoleRank(t *testing.T) {
	if !(db.AdminRoleRank("owner") > db.AdminRoleRank("support") && db.AdminRoleRank("support") > db.AdminRoleRank("readonly") && db.AdminRoleRank("readonly") > 0) {
		t.Fatal("role order")
	}
	if db.AdminRoleRank("admin") != 0 || db.AdminRoleRank("") != 0 {
		t.Fatal("unknown roles must rank 0")
	}
	for in, want := range map[string]string{
		" Ops@Example.UZ ": "ops@example.uz",
		"no-at-sign":       "",
		"@example.uz":      "",
		"a@b":              "",
		"a b@example.uz":   "",
		"x@example.uz,":    "",
	} {
		if got := db.NormalizeAdminEmail(in); got != want {
			t.Errorf("NormalizeAdminEmail(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestAdminOriginAllowed(t *testing.T) {
	a := &API{}
	check := func(origin, host string) bool {
		r := httptest.NewRequest("POST", "/api/v1/admin/tenants/x", nil)
		r.Host = host
		if origin != "" {
			r.Header.Set("Origin", origin)
		}
		return a.adminOriginAllowed(r)
	}
	if !check("https://admin.baribiz.uz", "api.baribiz.uz") {
		t.Fatal("default panel origin refused")
	}
	if !check("https://sync.baribiz.uz", "sync.baribiz.uz") {
		t.Fatal("same origin (panel served at /admin/) refused")
	}
	if check("https://evil.example", "sync.baribiz.uz") || check("", "sync.baribiz.uz") || check("null", "sync.baribiz.uz") {
		t.Fatal("foreign / missing origin accepted")
	}
	if check(adminDevOrigin, "localhost:8080") {
		t.Fatal("dev origin accepted without WEB_DEV")
	}
	a.WebDev = true
	if !check(adminDevOrigin, "localhost:8080") {
		t.Fatal("dev origin refused with WEB_DEV")
	}
	a.AdminAllowedOrigins = []string{"https://ops.example.uz"}
	if check("https://admin.baribiz.uz", "api.baribiz.uz") || !check("https://ops.example.uz", "api.baribiz.uz") {
		t.Fatal("ADMIN_ALLOWED_ORIGINS not honoured")
	}
}

func TestAdminStaticServing(t *testing.T) {
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "assets"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "index.html"), []byte("<!doctype html><title>panel</title>"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "assets", "app-1.js"), []byte("console.log(1)"), 0o644); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(filepath.Dir(dir), "secret.txt")
	_ = os.WriteFile(outside, []byte("TOP-SECRET"), 0o644)
	t.Cleanup(func() { _ = os.Remove(outside) })

	h := (&API{AdminStaticDir: dir}).Routes()
	get := func(path string) *httptest.ResponseRecorder {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest("GET", path, nil))
		return rec
	}
	if rec := get("/admin"); rec.Code != http.StatusMovedPermanently || rec.Header().Get("Location") != "/admin/" {
		t.Fatalf("/admin redirect: %d %q", rec.Code, rec.Header().Get("Location"))
	}
	for _, p := range []string{"/admin/", "/admin/mijozlar", "/admin/mijozlar/lic-abc", "/admin/assets/missing.js"} {
		rec := get(p)
		if rec.Code != 200 || !strings.Contains(rec.Body.String(), "<title>panel</title>") {
			t.Fatalf("%s: %d %s", p, rec.Code, rec.Body)
		}
		if !strings.Contains(rec.Header().Get("Content-Security-Policy"), "frame-ancestors 'none'") {
			t.Fatalf("%s: no CSP", p)
		}
	}
	rec := get("/admin/assets/app-1.js")
	if rec.Code != 200 || rec.Body.String() != "console.log(1)" || !strings.Contains(rec.Header().Get("Cache-Control"), "immutable") {
		t.Fatalf("asset: %d %q %q", rec.Code, rec.Body, rec.Header().Get("Cache-Control"))
	}
	for _, p := range []string{"/admin/../secret.txt", "/admin/%2e%2e/secret.txt", "/admin/..%2fsecret.txt"} {
		if rec := get(p); strings.Contains(rec.Body.String(), "TOP-SECRET") {
			t.Fatalf("%s escaped the static dir", p)
		}
	}
	// Without ADMIN_STATIC_DIR nothing is served at /admin/.
	off := (&API{}).Routes()
	rec = httptest.NewRecorder()
	off.ServeHTTP(rec, httptest.NewRequest("GET", "/admin/", nil))
	if rec.Code != 404 {
		t.Fatalf("/admin/ without ADMIN_STATIC_DIR: %d", rec.Code)
	}
}
