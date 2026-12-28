package handlers

import (
	"strings"
	"testing"
)

func TestAdminAlertRoutesAuth(t *testing.T) {
	good := strings.Repeat("Z", MinAdminTokenLen)
	paths := [][2]string{
		{"GET", "/api/v1/admin/alerts"},
		{"GET", "/api/v1/admin/alerts?status=all"},
		{"POST", "/api/v1/admin/alerts/1/ack"},
		{"GET", "/api/v1/admin/fleet"},
	}

	// No (or a too short) admin token: the API stays closed.
	off := (&API{LicenseAdminToken: strings.Repeat("Z", MinAdminTokenLen-1)}).Routes()
	for _, p := range paths {
		if rec := authedReq(off, p[0], p[1], good, nil); rec.Code != 503 {
			t.Fatalf("%s %s with admin disabled: %d", p[0], p[1], rec.Code)
		}
	}

	// A strong token works without the license registry; without PostgreSQL the answer is 501.
	a := &API{LicenseAdminToken: good}
	h := a.Routes()
	for _, p := range paths {
		if rec := authedReq(h, p[0], p[1], "wrong", nil); rec.Code != 401 {
			t.Fatalf("%s %s wrong token: %d", p[0], p[1], rec.Code)
		}
	}
	for _, p := range paths {
		rec := authedReq(h, p[0], p[1], good, nil)
		if rec.Code != 501 || !strings.Contains(rec.Body.String(), "alerts_require_postgresql") {
			t.Fatalf("%s %s without PostgreSQL: %d %s", p[0], p[1], rec.Code, rec.Body)
		}
	}
}
