package models

import (
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func TestQRTableRefIsStableOpaqueAndTokenBound(t *testing.T) {
	tok := strings.Repeat("a", 32)
	id := "01940000-0000-7000-8000-000000000005"
	ref := QRTableRef(tok, id)
	if !ValidQRTableRef(ref) || ref != QRTableRef(" "+tok+" ", id) {
		t.Fatalf("ref %q", ref)
	}
	// golden value: the kassa (desktop/src/cafe/qr_call.rs) must derive exactly the same ref
	if got := QRTableRef("AbCdEfGhIjKlMnOpQrStUvWx12345678", "t-5"); got != "6aff9a5f93" {
		t.Fatalf("golden ref = %q", got)
	}
	if QRTableRef(strings.Repeat("b", 32), id) == ref {
		t.Fatal("a new token must change every ref")
	}
	for _, bad := range []string{"", "abc", "ABCDEF0123", "abcdef012g", "abcdef01234"} {
		if ValidQRTableRef(bad) {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestQRCallEnabledNeedsMenuAndSwitch(t *testing.T) {
	cases := map[string]bool{
		`{"business_type":"cafe","qr_menu":true,"qr_call":true}`:     true,
		`{"business_type":"fastfood","qr_menu":true,"qr_call":true}`: true,
		`{"business_type":"cafe","qr_menu":false,"qr_call":true}`:    false,
		`{"business_type":"cafe","qr_menu":true}`:                    false,
		`{"business_type":"shop","qr_menu":true,"qr_call":true}`:     false,
		``:          false,
		`not json`:  false,
	}
	for raw, want := range cases {
		if got := QRCallEnabled(json.RawMessage(raw)); got != want {
			t.Errorf("%s: %v", raw, got)
		}
	}
}

func TestFindQRTableMatchesOnlyActiveTables(t *testing.T) {
	tok := strings.Repeat("c", 32)
	a, ok := ParseQRTable("t1", json.RawMessage(`{"id":"t1","label":" 5 ","is_active":true}`))
	if !ok || a.Label != "5" || !a.Active {
		t.Fatalf("parse: %+v %v", a, ok)
	}
	b, _ := ParseQRTable("t2", json.RawMessage(`{"label":"Ayvon","is_active":false}`))
	c, _ := ParseQRTable("t3", json.RawMessage(`{"label":"Old client"}`)) // no is_active = active
	if _, ok := ParseQRTable("t4", json.RawMessage(`{"label":"  "}`)); ok {
		t.Fatal("empty label accepted")
	}
	tables := []QRTable{a, b, c}
	if got, ok := FindQRTable(tok, tables, QRTableRef(tok, "t1")); !ok || got.Label != "5" {
		t.Fatalf("t1: %+v %v", got, ok)
	}
	if _, ok := FindQRTable(tok, tables, QRTableRef(tok, "t2")); ok {
		t.Fatal("inactive table matched")
	}
	if _, ok := FindQRTable(tok, tables, QRTableRef(tok, "t3")); !ok {
		t.Fatal("table without is_active not matched")
	}
	if _, ok := FindQRTable(strings.Repeat("d", 32), tables, QRTableRef(tok, "t1")); ok {
		t.Fatal("ref of another token matched")
	}
}

func TestQRCallBlockedCooldownLiveAndCap(t *testing.T) {
	now := time.Date(2026, 12, 27, 12, 0, 0, 0, time.UTC)
	row := func(shop, ref, kind string, ago time.Duration, acked bool) QRCallRow {
		return QRCallRow{ShopID: shop, Call: QRCall{ID: ref + kind, TableRef: ref, Kind: kind}, Created: now.Add(-ago), Acked: acked}
	}
	rows := []QRCallRow{
		row("s", "r1", QRCallWaiter, 10*time.Second, true),  // acked but inside the cooldown
		row("s", "r2", QRCallWaiter, 5*time.Minute, false),  // live
		row("s", "r3", QRCallWaiter, 5*time.Minute, true),   // acked, cooldown over
		row("s", "r4", QRCallWaiter, 20*time.Minute, false), // expired
		row("x", "r5", QRCallWaiter, 10*time.Second, false), // other shop
	}
	for _, c := range []struct {
		ref, kind string
		want      bool
	}{
		{"r1", QRCallWaiter, true}, {"r1", QRCallBill, false}, {"r2", QRCallWaiter, true},
		{"r3", QRCallWaiter, false}, {"r4", QRCallWaiter, false}, {"r5", QRCallWaiter, false},
	} {
		if got := QRCallBlocked(rows, "s", c.ref, c.kind, now); got != c.want {
			t.Errorf("%s/%s: %v", c.ref, c.kind, got)
		}
	}
	live := LiveQRCalls(rows, "s", now)
	if len(live) != 1 || live[0].TableRef != "r2" {
		t.Fatalf("live = %+v", live)
	}
	var many []QRCallRow
	for i := 0; i < QRCallMaxPending; i++ {
		many = append(many, row("s", "m", QRCallBill, time.Duration(i+61)*time.Second/100, false))
		many[i].Call.TableRef = strings.Repeat("m", i%7+1)
	}
	if !QRCallBlocked(many, "s", "fresh", QRCallWaiter, now) {
		t.Fatal("cap not enforced")
	}
}

func TestCleanQRCallIDs(t *testing.T) {
	ids := []string{" a ", "a", "", strings.Repeat("x", 65), "b"}
	if got := CleanQRCallIDs(ids); strings.Join(got, ",") != "a,b" {
		t.Fatalf("%v", got)
	}
	big := make([]string, 300)
	for i := range big {
		big[i] = strings.Repeat("i", i%60+1) + string(rune('a'+i%26))
	}
	if got := CleanQRCallIDs(big); len(got) > QRCallMaxAck {
		t.Fatalf("len %d", len(got))
	}
}
