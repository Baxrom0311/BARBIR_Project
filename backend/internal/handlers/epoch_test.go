package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// epochLocalStore is the JSON store with a server data epoch bolted on (the PostgreSQL store has a real one).
type epochLocalStore struct {
	*db.LocalStore
	epoch string
	err   error
}

func (s *epochLocalStore) DataEpoch(context.Context) (string, error) { return s.epoch, s.err }

func openEpochStore(t *testing.T, epoch string, err error) *epochLocalStore {
	t.Helper()
	ls, oerr := db.OpenLocal(filepath.Join(t.TempDir(), "epoch.json"))
	if oerr != nil {
		t.Fatalf("open local store: %v", oerr)
	}
	t.Cleanup(ls.Close)
	return &epochLocalStore{LocalStore: ls, epoch: epoch, err: err}
}

func getHealth(t *testing.T, router http.Handler) (*httptest.ResponseRecorder, map[string]any) {
	t.Helper()
	rec := httptest.NewRecorder()
	router.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/health", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("/health: %d %s", rec.Code, rec.Body.String())
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode /health: %v", err)
	}
	return rec, body
}

func pushEpochEvents(t *testing.T, router http.Handler, events []models.OutboxEvent) (*httptest.ResponseRecorder, models.SyncPushResponse) {
	t.Helper()
	raw, _ := json.Marshal(models.SyncPushRequest{DeviceID: "pos-1", Events: events})
	req := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(raw))
	req.Header.Set("Authorization", "Bearer secret-token")
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	router.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("push: %d %s", rec.Code, rec.Body.String())
	}
	var resp models.SyncPushResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatalf("decode push: %v", err)
	}
	return rec, resp
}

func TestDataEpochIsInHealthAndPushReplies(t *testing.T) {
	const epoch = "0193f1a2-7c4e-7a10-9d2b-5e6f7a8b9c0d"
	store := openEpochStore(t, epoch, nil)
	router := (&API{Store: store, SyncToken: "secret-token"}).Routes()

	rec, body := getHealth(t, router)
	if body["data_epoch"] != epoch || rec.Header().Get("X-Data-Epoch") != epoch {
		t.Fatalf("health epoch: body=%v header=%q", body["data_epoch"], rec.Header().Get("X-Data-Epoch"))
	}

	// An empty push (a kassa probing) carries it too.
	rec, resp := pushEpochEvents(t, router, nil)
	if resp.DataEpoch != epoch || rec.Header().Get("X-Data-Epoch") != epoch {
		t.Fatalf("empty push epoch: body=%q header=%q", resp.DataEpoch, rec.Header().Get("X-Data-Epoch"))
	}

	rec, resp = pushEpochEvents(t, router, []models.OutboxEvent{{
		ID:        "ev-cr-1",
		EventType: "cart_removal",
		EntityID:  "cr-1",
		Payload:   json.RawMessage(`{"id":"cr-1","shift_id":"s1","product_id":"p1","product_name":"Cola","qty_base":2,"unit":"dona","amount":24000,"action":"remove","created_at":"2026-12-28T10:00:00Z"}`),
		CreatedAt: "2026-12-28T10:00:00Z",
	}})
	if len(resp.AcceptedIDs) != 1 || resp.AcceptedIDs[0] != "ev-cr-1" {
		t.Fatalf("cart_removal must be accepted: %+v", resp)
	}
	if resp.DataEpoch != epoch || rec.Header().Get("X-Data-Epoch") != epoch {
		t.Fatalf("push epoch: body=%q header=%q", resp.DataEpoch, rec.Header().Get("X-Data-Epoch"))
	}

	// The restore runbook rotates the epoch: the very next replies show the new value.
	store.epoch = "rotated-epoch"
	rec, body = getHealth(t, router)
	if body["data_epoch"] != "rotated-epoch" || rec.Header().Get("X-Data-Epoch") != "rotated-epoch" {
		t.Fatalf("rotated epoch not served: %v", body["data_epoch"])
	}
}

func TestDataEpochIsOmittedWhenTheStoreHasNoneOrCannotReadIt(t *testing.T) {
	plain, err := db.OpenLocal(filepath.Join(t.TempDir(), "plain.json"))
	if err != nil {
		t.Fatalf("open local store: %v", err)
	}
	defer plain.Close()
	broken := openEpochStore(t, "never-shown", errors.New("db down"))

	for name, store := range map[string]db.Repository{"no epoch": plain, "unreadable": broken} {
		router := (&API{Store: store, SyncToken: "secret-token"}).Routes()
		rec, body := getHealth(t, router)
		if _, ok := body["data_epoch"]; ok || rec.Header().Get("X-Data-Epoch") != "" {
			t.Fatalf("%s: health must not carry an epoch: %v / %q", name, body, rec.Header().Get("X-Data-Epoch"))
		}
		rec, _ = pushEpochEvents(t, router, nil)
		if bytes.Contains(rec.Body.Bytes(), []byte("data_epoch")) || rec.Header().Get("X-Data-Epoch") != "" {
			t.Fatalf("%s: push must not carry an epoch: %s", name, rec.Body.String())
		}
	}
}
