package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// shiftRepo is an in-memory ShiftStore keyed by shop (the PostgreSQL one is tested in internal/db).
type shiftRepo struct {
	*shopRepo
	lastList   db.ShiftFilter
	listShop   string
	acceptCash int64
	acceptBy   string
	acceptErr  error
}

func (r *shiftRepo) ListShifts(ctx context.Context, f db.ShiftFilter) ([]models.ShiftView, string, error) {
	r.lastList, r.listShop = f, db.ShopFrom(ctx)
	if f.Cursor == "bad" {
		return nil, "", db.ErrInvalidShiftCursor
	}
	return []models.ShiftView{{ID: "s1", Status: "closed", Attention: []string{"pending_handover"}, CloseKind: "normal", Counted: true, HandoverStatus: "pending"}}, "next1", nil
}
func (r *shiftRepo) ShiftSummary(ctx context.Context, _ time.Time) (models.ShiftSummary, error) {
	return models.ShiftSummary{PendingHandover: 2, BigDiffThreshold: 10000}, nil
}
func (r *shiftRepo) GetShift(ctx context.Context, id string, _ time.Time) (*models.ShiftView, []models.CashOp, error) {
	if id != "s1" {
		return nil, nil, db.ErrShiftNotFound
	}
	return &models.ShiftView{ID: "s1", Attention: []string{}}, []models.CashOp{{ID: "op1", Kind: "out"}}, nil
}
func (r *shiftRepo) AcceptShift(ctx context.Context, id string, cash int64, by string, _ time.Time) (*models.ShiftView, error) {
	r.acceptCash, r.acceptBy = cash, by
	if r.acceptErr != nil {
		return nil, r.acceptErr
	}
	return &models.ShiftView{ID: id, HandoverStatus: "accepted", Attention: []string{}}, nil
}

func newShiftEnv(t *testing.T) (*shiftRepo, http.Handler, string) {
	t.Helper()
	repo := &shiftRepo{shopRepo: newShopRepo(t)}
	a, _ := licAPI(t, "")
	a.Store = repo
	return repo, a.Routes(), a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA")
}

func TestShiftsAPIAuthAndShape(t *testing.T) {
	repo, h, tok := newShiftEnv(t)
	for _, c := range []struct{ method, path string }{
		{"GET", "/api/v1/shifts"}, {"GET", "/api/v1/shifts/summary"}, {"GET", "/api/v1/shifts/s1"}, {"POST", "/api/v1/shifts/s1/accept"},
	} {
		if rec := authedReq(h, c.method, c.path, "", nil); rec.Code != http.StatusUnauthorized {
			t.Errorf("%s %s without token: %d", c.method, c.path, rec.Code)
		}
		if rec := authedReq(h, c.method, c.path, "garbage", nil); rec.Code != http.StatusUnauthorized {
			t.Errorf("%s %s bad token: %d", c.method, c.path, rec.Code)
		}
	}

	rec := authedReq(h, "GET", "/api/v1/shifts?status=attention&cashier=Dilnoza&kassa_no=2&limit=10&from=2026-12-01T00:00:00Z&to=2026-12-31T00:00:00Z&cursor=c1", tok, nil)
	if rec.Code != 200 {
		t.Fatalf("list %d %s", rec.Code, rec.Body)
	}
	var out struct {
		Shifts     []map[string]any `json:"shifts"`
		NextCursor *string          `json:"next_cursor"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil || len(out.Shifts) != 1 || out.NextCursor == nil || *out.NextCursor != "next1" {
		t.Fatalf("list body %s", rec.Body)
	}
	f := repo.lastList
	if f.Status != "attention" || f.Cashier != "Dilnoza" || f.KassaNo != 2 || f.Limit != 10 || f.Cursor != "c1" || f.From == nil || f.To == nil || repo.listShop == "" {
		t.Fatalf("filter %+v shop %q", f, repo.listShop)
	}
	for _, k := range []string{"kassa_no", "handover_at", "handover_by", "is_forgotten", "attention", "net_profit", "close_kind", "counted", "handover_status", "handover_cash", "staff_id", "closed_by"} {
		if _, ok := out.Shifts[0][k]; !ok {
			t.Errorf("ShiftView misses %s", k)
		}
	}

	for _, q := range []string{"status=bogus", "limit=0", "limit=999", "kassa_no=x", "from=yesterday", "to=2026-12-01"} {
		if rec := authedReq(h, "GET", "/api/v1/shifts?"+q, tok, nil); rec.Code != 400 {
			t.Errorf("?%s -> %d", q, rec.Code)
		}
	}
	if rec := authedReq(h, "GET", "/api/v1/shifts?cursor=bad", tok, nil); rec.Code != 400 || !strings.Contains(rec.Body.String(), "invalid_cursor") {
		t.Errorf("bad cursor %d %s", rec.Code, rec.Body)
	}

	rec = authedReq(h, "GET", "/api/v1/shifts/summary", tok, nil)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"pending_handover":2`) || !strings.Contains(rec.Body.String(), `"big_diff_threshold":10000`) {
		t.Fatalf("summary %d %s", rec.Code, rec.Body)
	}
	rec = authedReq(h, "GET", "/api/v1/shifts/s1", tok, nil)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"cash_ops":[{`) {
		t.Fatalf("get %d %s", rec.Code, rec.Body)
	}
	if rec = authedReq(h, "GET", "/api/v1/shifts/zzz", tok, nil); rec.Code != 404 {
		t.Fatalf("get missing %d", rec.Code)
	}
	if strings.Contains(strings.ToLower(rec.Body.String()), "pin") {
		t.Fatal("response mentions pin")
	}
}

func TestShiftsAcceptAPI(t *testing.T) {
	repo, h, tok := newShiftEnv(t)
	post := func(body string) *httptest.ResponseRecorder {
		return authedReq(h, "POST", "/api/v1/shifts/s1/accept", tok, []byte(body))
	}
	if rec := post(`{"received_cash":3454000}`); rec.Code != 200 || repo.acceptCash != 3454000 || repo.acceptBy != "Egasi (telefon)" || !strings.Contains(rec.Body.String(), `"accepted"`) {
		t.Fatalf("accept %d %s %d %q", rec.Code, rec.Body, repo.acceptCash, repo.acceptBy)
	}
	if rec := post(`{"received_cash":0,"accepted_by":"  baxrom "}`); rec.Code != 200 || repo.acceptBy != "baxrom" {
		t.Fatalf("zero cash %d %q", rec.Code, repo.acceptBy)
	}
	for _, b := range []string{`{"received_cash":-1}`, `{}`, `{"received_cash":"x"}`, `nope`, ``} {
		if rec := post(b); rec.Code != 400 || !strings.Contains(rec.Body.String(), "invalid_amount") {
			t.Errorf("body %q -> %d %s", b, rec.Code, rec.Body)
		}
	}
	repo.acceptErr = db.ErrShiftNotPending
	if rec := post(`{"received_cash":1}`); rec.Code != 409 {
		t.Errorf("not pending -> %d", rec.Code)
	}
	repo.acceptErr = db.ErrShiftNotFound
	if rec := post(`{"received_cash":1}`); rec.Code != 404 {
		t.Errorf("not found -> %d", rec.Code)
	}
	repo.acceptErr = db.ErrBusy
	if rec := post(`{"received_cash":1}`); rec.Code != 503 {
		t.Errorf("busy -> %d", rec.Code)
	}
}

func TestShiftsNotImplementedOnLocalStore(t *testing.T) {
	a, _ := licAPI(t, "")
	a.Store = newShopRepo(t)
	h := a.Routes()
	tok := a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA")
	for _, p := range []string{"/api/v1/shifts", "/api/v1/shifts/summary", "/api/v1/shifts/x"} {
		if rec := authedReq(h, "GET", p, tok, nil); rec.Code != http.StatusNotImplemented {
			t.Errorf("%s -> %d", p, rec.Code)
		}
	}
}
