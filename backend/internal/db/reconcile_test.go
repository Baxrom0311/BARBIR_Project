package db

import (
	"context"
	"encoding/json"
	"regexp"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestFillProductWireFields(t *testing.T) {
	raw := []byte(`{"id":"p1","name":"Cola","sale_price":1600}`)
	out, ok := fillProductWireFields(raw, 700, true, true, true)
	if !ok {
		t.Fatal("not ok")
	}
	var m map[string]any
	if err := json.Unmarshal(out, &m); err != nil {
		t.Fatal(err)
	}
	if m["cost_price"] != float64(700) || m["is_active"] != true || m["name"] != "Cola" || m["sale_price"] != float64(1600) {
		t.Fatalf("filled payload: %s", out)
	}

	// fields the sender did send are never overwritten
	raw = []byte(`{"id":"p1","cost_price":5,"is_active":false}`)
	out, ok = fillProductWireFields(raw, 700, true, false, false)
	if !ok {
		t.Fatal("not ok")
	}
	m = nil
	if err := json.Unmarshal(out, &m); err != nil {
		t.Fatal(err)
	}
	if m["cost_price"] != float64(5) || m["is_active"] != false {
		t.Fatalf("sent fields must stay: %s", out)
	}

	// only the missing one is filled
	out, ok = fillProductWireFields([]byte(`{"id":"p1","is_active":false}`), 700, true, true, false)
	m = nil
	if err := json.Unmarshal(out, &m); !ok || err != nil || m["cost_price"] != float64(700) || m["is_active"] != false {
		t.Fatalf("partial fill: %s %v", out, err)
	}

	for _, bad := range []string{``, `null`, `[1]`, `{oops`} {
		if _, ok := fillProductWireFields([]byte(bad), 1, true, true, true); ok {
			t.Fatalf("%q must not be accepted", bad)
		}
	}
}

func TestSchemaMigrationsListIsConsistent(t *testing.T) {
	re := regexp.MustCompile(`^\d{3}$`)
	seen := map[string]bool{}
	prev := 0
	for _, m := range schemaMigrations {
		if !re.MatchString(m.version) || m.name == "" {
			t.Fatalf("bad migration entry %+v", m)
		}
		if seen[m.version] {
			t.Fatalf("duplicate version %s", m.version)
		}
		seen[m.version] = true
		n := 0
		for _, c := range m.version {
			n = n*10 + int(c-'0')
		}
		// strictly increasing and gap-free from 001 (006 is a documented no-op)
		if n != prev+1 {
			t.Fatalf("version %s does not follow %03d", m.version, prev)
		}
		prev = n
		if strings.TrimSpace(m.sql) == "" {
			t.Fatalf("migration %s has no SQL", m.version)
		}
	}
	if len(schemaMigrations) < 15 {
		t.Fatalf("migrations missing: %d", len(schemaMigrations))
	}
	if migrationChecksum("a") == migrationChecksum("b") || migrationChecksum("a") != migrationChecksum("a") {
		t.Fatal("checksum must be deterministic and content dependent")
	}
}

func TestLocalStoreAcceptsUnknownEventTypes(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	eff, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("n1", "loyalty_points", `{"id":"x","points":5}`),
		ev("n2", "loyalty_points", `{not json`),
		ev("n3", "", `{}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 1 || eff.AcceptedIDs[0] != "n1" || len(eff.RejectedIDs) != 2 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	r, err := ls.PullEvents(ctx, "b", 0, 50)
	if err != nil || len(r.Events) != 1 || r.Events[0].EventType != "loyalty_points" {
		t.Fatalf("unknown event must be relayed: %+v %v", r, err)
	}
}

func TestLocalStoreRelaysCostAndActiveWhenSenderOmittedThem(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("u1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":1,"cost_price":700,"sale_price":1500,"is_active":true,"updated_at":"U1"}`),
		ev("u2", "product_upsert", `{"id":"p1","name":"Cola 2","barcode":"111","pack_qty":1,"sale_price":1600,"updated_at":"U2"}`),
	}); err != nil {
		t.Fatal(err)
	}
	r, err := ls.PullEvents(ctx, "b", 0, 50)
	if err != nil {
		t.Fatal(err)
	}
	var m map[string]any
	for _, e := range r.Events {
		if e.EventID == "u2" {
			if err := json.Unmarshal(e.Payload, &m); err != nil {
				t.Fatal(err)
			}
		}
	}
	if m == nil || m["cost_price"] != float64(700) || m["is_active"] != true || m["name"] != "Cola 2" {
		t.Fatalf("relayed payload: %v", m)
	}
}
