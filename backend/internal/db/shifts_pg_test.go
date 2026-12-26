package db

import (
	"context"
	"encoding/json"
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func shiftTestStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE staff, cash_ops`); err != nil {
		t.Fatal(err)
	}
	return st, ctx
}

func push(t *testing.T, st *Store, ctx context.Context, dev string, evs ...models.OutboxEvent) *SyncEffects {
	t.Helper()
	eff, err := st.ProcessSyncBatch(ctx, dev, evs)
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.RejectedIDs) != 0 || len(eff.AcceptedIDs) != len(evs) {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	return eff
}

func shiftJSON(id string, num int, status, extra string) string {
	closedAt, actual := "null", "null"
	if status == "closed" {
		closedAt, actual = `"2026-12-20T10:00:00Z"`, "3454000"
	}
	if extra != "" {
		extra = "," + extra
	}
	return `{"id":"` + id + `","shift_number":` + itoa(num) + `,"cashier_name":"Dilnoza","opened_at":"2026-12-20T02:00:00Z","closed_at":` + closedAt +
		`,"opening_cash":500000,"expected_cash":3464000,"actual_cash":` + actual + `,"cash_diff":null,"status":"` + status + `","kassa_no":1` + extra + `}`
}

func logTypes(t *testing.T, st *Store, ctx context.Context) []string {
	t.Helper()
	r, err := st.PullEvents(ctx, "someone-else", 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range r.Events {
		out = append(out, e.EventType+":"+e.EntityID)
	}
	return out
}

func TestPostgresShiftEventsLifecycle(t *testing.T) {
	st, ctx := shiftTestStore(t)

	// open, then close with the new fields: the open row becomes the closed one.
	push(t, st, ctx, "k1", ev("o1", "shift_open", shiftJSON("sh1", 1, "open", `"staff_id":"st1"`)))
	var status string
	if err := st.pool.QueryRow(ctx, `SELECT status FROM shifts WHERE id='sh1'`).Scan(&status); err != nil || status != "open" {
		t.Fatalf("status=%q err=%v", status, err)
	}
	eff := push(t, st, ctx, "k1", ev("c1", "shift_close", shiftJSON("sh1", 1, "closed",
		`"staff_id":"st1","closed_by":"Dilnoza","close_kind":"normal","counted":true,"handover_status":"pending","handover_cash":null`)))
	if len(eff.ClosedShift) != 1 {
		t.Fatalf("closed effects %d", len(eff.ClosedShift))
	}
	var hs, ck, cb, sid string
	var counted bool
	var act *int64
	if err := st.pool.QueryRow(ctx, `SELECT status, handover_status, close_kind, closed_by, staff_id, counted, actual_cash FROM shifts WHERE id='sh1'`).
		Scan(&status, &hs, &ck, &cb, &sid, &counted, &act); err != nil {
		t.Fatal(err)
	}
	if status != "closed" || hs != "pending" || ck != "normal" || cb != "Dilnoza" || sid != "st1" || !counted || act == nil || *act != 3454000 {
		t.Fatalf("row: %s %s %s %s %s %v %v", status, hs, ck, cb, sid, counted, act)
	}

	// duplicate close under a NEW event id: ignored, not logged, no effect; a late open never reopens.
	eff = push(t, st, ctx, "k1",
		ev("c1b", "shift_close", shiftJSON("sh1", 1, "closed", `"handover_status":"accepted","close_kind":"forced"`)),
		ev("o1b", "shift_open", shiftJSON("sh1", 1, "open", "")))
	if len(eff.ClosedShift) != 0 {
		t.Fatal("duplicate close must not report an effect")
	}
	if err := st.pool.QueryRow(ctx, `SELECT status, handover_status, close_kind FROM shifts WHERE id='sh1'`).Scan(&status, &hs, &ck); err != nil || status != "closed" || hs != "pending" || ck != "normal" {
		t.Fatalf("row changed: %s %s %s %v", status, hs, ck, err)
	}

	// closed arrives first, open later: stays closed. Old desktop close (no new fields): documented defaults.
	push(t, st, ctx, "k2", ev("c2", "shift_close", shiftJSON("sh2", 2, "closed", "")))
	push(t, st, ctx, "k2", ev("o2", "shift_open", shiftJSON("sh2", 2, "open", "")))
	if err := st.pool.QueryRow(ctx, `SELECT status, handover_status, close_kind, counted, handover_cash FROM shifts WHERE id='sh2'`).Scan(&status, &hs, &ck, &counted, &act); err != nil {
		t.Fatal(err)
	}
	if status != "closed" || hs != "none" || ck != "normal" || !counted || act != nil {
		t.Fatalf("old payload defaults: %s %s %s %v %v", status, hs, ck, counted, act)
	}

	// staff: last writer wins by updated_at, an older write is ignored but still relayed.
	push(t, st, ctx, "k1",
		ev("s1", "staff_upsert", `{"id":"st1","full_name":"Dilnoza","role":"kassir","pin_hash":"h1","active":true,"updated_at":"2026-12-20T05:00:00Z"}`),
		ev("s2", "staff_upsert", `{"id":"st1","full_name":"OLD","role":"kassir","pin_hash":"h0","active":false,"updated_at":"2026-12-19T05:00:00Z"}`))
	var name, pin string
	var active bool
	if err := st.pool.QueryRow(ctx, `SELECT full_name, pin_hash, active FROM staff WHERE id='st1'`).Scan(&name, &pin, &active); err != nil || name != "Dilnoza" || pin != "h1" || !active {
		t.Fatalf("staff: %s %s %v %v", name, pin, active, err)
	}
	push(t, st, ctx, "k1", ev("s3", "staff_upsert", `{"id":"st1","full_name":"Dilnoza K","role":"kassir","pin_hash":"h2","active":true,"updated_at":"2026-12-20T06:00:00Z"}`))
	if err := st.pool.QueryRow(ctx, `SELECT full_name, pin_hash FROM staff WHERE id='st1'`).Scan(&name, &pin); err != nil || name != "Dilnoza K" || pin != "h2" {
		t.Fatalf("staff newer: %s %s %v", name, pin, err)
	}

	// cash ops: idempotent, bad kind rejected.
	op := `{"id":"op1","shift_id":"sh1","kind":"out","amount_uzs":25000,"reason":"Inkassatsiya","note":"","counterpart_shift_id":null,"created_by":"Dilnoza","created_at":"2026-12-20T07:00:00Z"}`
	push(t, st, ctx, "k1", ev("op-e1", "cash_op", op), ev("op-e2", "cash_op", op))
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM cash_ops`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("cash_ops %d %v", n, err)
	}
	rej, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{ev("op-bad", "cash_op", strings.Replace(op, `"out"`, `"weird"`, 1)), ev("st-bad", "staff_upsert", `{"full_name":"x"}`)})
	if err != nil || len(rej.RejectedIDs) != 2 {
		t.Fatalf("bad events: %+v %v", rej, err)
	}

	// handover accept: applied once; second ignored (not logged); unknown shift relayed.
	acc := func(cash int64, by string) string {
		return `{"shift_id":"sh1","received_cash":` + itoa(int(cash)) + `,"accepted_by":"` + by + `","accepted_at":"2026-12-20T11:00:00Z","source":"desktop"}`
	}
	push(t, st, ctx, "k3", ev("h1", "handover_accept", acc(3450000, "baxrom")), ev("h2", "handover_accept", acc(1, "other")))
	var hc *int64
	var hat, hby string
	if err := st.pool.QueryRow(ctx, `SELECT handover_status, handover_cash, handover_at, handover_by FROM shifts WHERE id='sh1'`).Scan(&hs, &hc, &hat, &hby); err != nil {
		t.Fatal(err)
	}
	if hs != "accepted" || hc == nil || *hc != 3450000 || hby != "baxrom" || hat != "2026-12-20T11:00:00Z" {
		t.Fatalf("accept: %s %v %s %s", hs, hc, hat, hby)
	}
	push(t, st, ctx, "k3", ev("h3", "handover_accept", `{"shift_id":"unknown","received_cash":5,"accepted_by":"x","accepted_at":"t","source":"desktop"}`))
	// an OPEN shift is not accepted
	push(t, st, ctx, "k1", ev("o3", "shift_open", shiftJSON("sh3", 3, "open", "")))
	push(t, st, ctx, "k3", ev("h4", "handover_accept", `{"shift_id":"sh3","received_cash":5,"accepted_by":"x","accepted_at":"t","source":"desktop"}`))
	if err := st.pool.QueryRow(ctx, `SELECT handover_status FROM shifts WHERE id='sh3'`).Scan(&hs); err != nil || hs != "none" {
		t.Fatalf("open shift handover %s %v", hs, err)
	}

	// sync_log: events with an effect are kept verbatim; ignored duplicates are not logged.
	got := strings.Join(logTypes(t, st, ctx), ",")
	for _, must := range []string{"shift_open:o1", "shift_close:c1", "staff_upsert:s1", "staff_upsert:s2", "staff_upsert:s3", "cash_op:op-e1", "handover_accept:h1", "handover_accept:h3", "shift_close:c2"} {
		if !strings.Contains(got, must) {
			t.Errorf("sync_log misses %s: %s", must, got)
		}
	}
	for _, mustNot := range []string{"c1b", "o1b", "op-e2", "handover_accept:h2", "handover_accept:h4"} {
		if strings.Contains(got, mustNot) {
			t.Errorf("sync_log must not contain %s: %s", mustNot, got)
		}
	}
	r, _ := st.PullEvents(ctx, "x", 0, 500)
	for _, e := range r.Events {
		if e.EventType == "staff_upsert" && e.EntityID == "s1" {
			var m map[string]any
			if json.Unmarshal(e.Payload, &m) != nil || m["pin_hash"] != "h1" {
				t.Fatalf("staff payload not verbatim: %s", e.Payload)
			}
		}
	}
}

func TestPostgresShiftViewsAndAccept(t *testing.T) {
	st, ctx := shiftTestStore(t)
	now := time.Date(2026, 12, 20, 12, 0, 0, 0, time.UTC) // 17:00 Tashkent

	mk := func(id string, num int, opened, status string, extra string) models.OutboxEvent {
		closedAt := "null"
		if status == "closed" {
			closedAt = `"2026-12-20T09:00:00Z"`
		}
		return ev("e-"+id, map[string]string{"open": "shift_open", "closed": "shift_close"}[status],
			`{"id":"`+id+`","shift_number":`+itoa(num)+`,"cashier_name":"Dilnoza","opened_at":"`+opened+`","closed_at":`+closedAt+`,"status":"`+status+`","kassa_no":1`+extra+`}`)
	}
	push(t, st, ctx, "k1",
		mk("a", 1, "2026-12-20T05:00:00Z", "open", ""),                       // open 7h, same Tashkent day: fine
		mk("b", 2, "2026-12-19T15:00:00Z", "open", ""),                       // opened on the previous Tashkent day (20:00 on 19th): forgotten
		mk("c", 3, "2026-12-20T00:30:00Z", "open", `,"cashier_name":"Aziz"`), // 11.5h, same Tashkent day... still fine
		mk("d", 4, "2026-12-20T02:00:00Z", "closed", `,"handover_status":"pending","cash_diff":-15000,"actual_cash":100,"expected_cash":15100`),
		mk("e", 5, "2026-12-20T02:00:00Z", "closed", `,"handover_status":"pending","close_kind":"by_other","counted":false,"cash_diff":0`),
		mk("f", 6, "2026-12-20T02:00:00Z", "closed", `,"handover_status":"none","cash_diff":9999`),
		mk("g", 7, "2026-12-01T02:00:00Z", "closed", `,"handover_status":"accepted","cash_diff":-50000`), // old big diff: outside 14 days? closed_at is 09:00 today -> counts
	)
	// make g's closed_at old
	if _, err := st.pool.Exec(ctx, `UPDATE shifts SET closed_at='2026-12-01T09:00:00Z' WHERE id='g'`); err != nil {
		t.Fatal(err)
	}
	push(t, st, ctx, "k1", ev("op1", "cash_op", `{"id":"op1","shift_id":"d","kind":"in","amount_uzs":10,"created_at":"2026-12-20T03:00:00Z","counterpart_shift_id":"e"}`))

	ids := func(f ShiftFilter) []string {
		f.Now = now
		list, _, err := st.ListShifts(ctx, f)
		if err != nil {
			t.Fatal(err)
		}
		var o []string
		for _, v := range list {
			o = append(o, v.ID)
		}
		return o
	}
	eq := func(name string, got []string, want string) {
		t.Helper()
		if strings.Join(got, "") != want {
			t.Errorf("%s: got %v want %s", name, got, want)
		}
	}
	// ordered by opened time (then id), never by the per-kassa shift_number
	eq("all newest first", ids(ShiftFilter{}), "afedcbg")
	eq("open", ids(ShiftFilter{Status: "open"}), "acb")
	eq("closed", ids(ShiftFilter{Status: "closed"}), "fedg")
	eq("pending", ids(ShiftFilter{Status: "pending"}), "ed")
	eq("forgotten", ids(ShiftFilter{Status: "forgotten"}), "b")
	eq("attention", ids(ShiftFilter{Status: "attention"}), "edb")
	eq("cashier", ids(ShiftFilter{Cashier: "aziz"}), "c")
	eq("kassa", ids(ShiftFilter{KassaNo: 2}), "")
	from := time.Date(2026, 12, 20, 0, 0, 0, 0, time.UTC)
	eq("from", ids(ShiftFilter{From: &from}), "afedc")

	// pagination
	p1, cur, err := st.ListShifts(ctx, ShiftFilter{Limit: 3, Now: now})
	if err != nil || len(p1) != 3 || cur == "" || p1[0].ID != "a" || p1[2].ID != "e" {
		t.Fatalf("page1 %v %q %v", p1, cur, err)
	}
	p2, cur2, err := st.ListShifts(ctx, ShiftFilter{Limit: 3, Cursor: cur, Now: now})
	if err != nil || len(p2) != 3 || cur2 == "" || p2[0].ID != "d" || p2[2].ID != "b" {
		t.Fatalf("page2 %v %v", p2, err)
	}
	p3, cur3, err := st.ListShifts(ctx, ShiftFilter{Limit: 3, Cursor: cur2, Now: now})
	if err != nil || len(p3) != 1 || cur3 != "" || p3[0].ID != "g" {
		t.Fatalf("page3 %v %q %v", p3, cur3, err)
	}
	if _, _, err := st.ListShifts(ctx, ShiftFilter{Cursor: "!!", Now: now}); !errors.Is(err, ErrInvalidShiftCursor) {
		t.Fatalf("bad cursor: %v", err)
	}

	sum, err := st.ShiftSummary(ctx, now)
	if err != nil {
		t.Fatal(err)
	}
	if sum.PendingHandover != 2 || sum.ForgottenOpen != 1 || sum.BigDiff != 1 || sum.Uncounted != 1 || sum.BigDiffThreshold != 10000 {
		t.Fatalf("summary %+v", sum)
	}

	// views: attention flags
	list, _, _ := st.ListShifts(ctx, ShiftFilter{Now: now})
	flags := map[string]string{}
	for _, v := range list {
		flags[v.ID] = strings.Join(v.Attention, "+")
		if v.Attention == nil {
			t.Fatalf("attention must be [] not nil (%s)", v.ID)
		}
	}
	if flags["b"] != "forgotten" || flags["d"] != "pending_handover+big_diff" || flags["e"] != "pending_handover+uncounted" || flags["g"] != "" || flags["a"] != "" {
		t.Fatalf("flags %v", flags)
	}

	v, ops, err := st.GetShift(ctx, "d", now)
	if err != nil || v.ID != "d" || len(ops) != 1 || ops[0].CounterpartShiftID == nil || *ops[0].CounterpartShiftID != "e" {
		t.Fatalf("get: %+v %+v %v", v, ops, err)
	}
	if _, _, err := st.GetShift(ctx, "nope", now); !errors.Is(err, ErrShiftNotFound) {
		t.Fatal(err)
	}
	if _, _, err := st.GetShift(WithShop(ctx, "other-shop"), "d", now); !errors.Is(err, ErrShiftNotFound) {
		t.Fatalf("tenant leak: %v", err)
	}

	// accept
	if _, err := st.AcceptShift(ctx, "a", 1, "x", now); !errors.Is(err, ErrShiftNotPending) {
		t.Fatalf("open: %v", err)
	}
	if _, err := st.AcceptShift(ctx, "f", 1, "x", now); !errors.Is(err, ErrShiftNotPending) {
		t.Fatalf("none: %v", err)
	}
	if _, err := st.AcceptShift(ctx, "zz", 1, "x", now); !errors.Is(err, ErrShiftNotFound) {
		t.Fatalf("missing: %v", err)
	}
	if _, err := st.AcceptShift(ctx, "d", -1, "x", now); !errors.Is(err, ErrInvalidAmount) {
		t.Fatalf("neg: %v", err)
	}
	if _, err := st.AcceptShift(WithShop(ctx, "other-shop"), "d", 1, "x", now); !errors.Is(err, ErrShiftNotFound) {
		t.Fatalf("other shop accept: %v", err)
	}
	before, _ := st.PullEvents(ctx, "k2", 0, 500)
	got, err := st.AcceptShift(ctx, "d", 85100, "Egasi", now)
	if err != nil {
		t.Fatal(err)
	}
	if got.HandoverStatus != "accepted" || got.HandoverCash == nil || *got.HandoverCash != 85100 || got.HandoverBy != "Egasi" ||
		got.HandoverAt == nil || *got.HandoverAt != "2026-12-20T12:00:00Z" {
		t.Fatalf("accepted view %+v", got)
	}
	after, _ := st.PullEvents(ctx, "k2", before.NextCursor, 500)
	if len(after.Events) != 1 || after.Events[0].EventType != "handover_accept" || after.Events[0].EntityID != "d" {
		t.Fatalf("pull after accept: %+v", after.Events)
	}
	var h models.HandoverAccept
	if err := json.Unmarshal(after.Events[0].Payload, &h); err != nil || h.Source != "mobile" || h.ReceivedCash != 85100 || h.ShiftID != "d" || h.AcceptedBy != "Egasi" {
		t.Fatalf("event payload %s %v", after.Events[0].Payload, err)
	}
	if _, err := st.AcceptShift(ctx, "d", 1, "x", now); !errors.Is(err, ErrShiftNotPending) {
		t.Fatalf("second accept: %v", err)
	}
	sum, _ = st.ShiftSummary(ctx, now)
	if sum.PendingHandover != 1 {
		t.Fatalf("summary after accept %+v", sum)
	}

	// snapshot: new shift fields + cash_ops of the kassa
	page, err := st.Snapshot(ctx, SectionShifts, 1, "", 100)
	if err != nil || len(page.Items) != 7 || !strings.Contains(string(page.Items[0]), `"handover_status"`) {
		t.Fatalf("snapshot shifts: %v %v", page, err)
	}
	cp, err := st.Snapshot(ctx, SectionCashOps, 1, "", 100)
	if err != nil || len(cp.Items) != 1 || !strings.Contains(string(cp.Items[0]), `"op1"`) {
		t.Fatalf("snapshot cash_ops: %v %v", cp, err)
	}
	if other, _ := st.Snapshot(ctx, SectionCashOps, 2, "", 100); len(other.Items) != 0 {
		t.Fatal("cash_ops of another kassa leaked")
	}
}

func TestShiftJSONDefaults(t *testing.T) {
	var s models.Shift
	if err := json.Unmarshal([]byte(`{"id":"x","status":"closed"}`), &s); err != nil {
		t.Fatal(err)
	}
	if s.CloseKind != "normal" || !s.Counted || s.HandoverStatus != "none" || s.HandoverCash != nil || s.StaffID != "" {
		t.Fatalf("defaults: %+v", s)
	}
	if err := json.Unmarshal([]byte(`{"id":"x","counted":false,"close_kind":"forced","handover_status":"pending","handover_cash":5}`), &s); err != nil {
		t.Fatal(err)
	}
	if s.CloseKind != "forced" || s.Counted || s.HandoverStatus != "pending" || s.HandoverCash == nil || *s.HandoverCash != 5 {
		t.Fatalf("explicit: %+v", s)
	}
}

func TestLocalStoreShiftEvents(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		ev("o", "shift_open", shiftJSON("sh1", 1, "open", "")),
		ev("c", "shift_close", shiftJSON("sh1", 1, "closed", `"handover_status":"pending"`)),
		ev("c2", "shift_close", shiftJSON("sh1", 1, "closed", `"handover_status":"accepted"`)),
		ev("s", "staff_upsert", `{"id":"st1","full_name":"x","role":"kassir","pin_hash":"h","active":true,"updated_at":"2026-12-20T05:00:00Z"}`),
		ev("op", "cash_op", `{"id":"op1","shift_id":"sh1","kind":"out","amount_uzs":1}`),
		ev("h", "handover_accept", `{"shift_id":"sh1","received_cash":7,"accepted_by":"b","accepted_at":"t","source":"desktop"}`),
		ev("h2", "handover_accept", `{"shift_id":"sh1","received_cash":9,"accepted_by":"b","accepted_at":"t","source":"desktop"}`),
		ev("bad", "cash_op", `{"id":""}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 7 || len(eff.RejectedIDs) != 1 || len(eff.ClosedShift) != 1 {
		t.Fatalf("effects %+v", eff)
	}
	sh := st.data.Shifts["sh1"]
	if sh.Status != "closed" || sh.HandoverStatus != "accepted" || sh.HandoverCash == nil || *sh.HandoverCash != 7 {
		t.Fatalf("shift %+v", sh)
	}
	r, _ := st.PullEvents(ctx, "other", 0, 100)
	var types []string
	for _, e := range r.Events {
		types = append(types, e.EventType)
	}
	if strings.Join(types, ",") != "shift_open,shift_close,staff_upsert,cash_op,handover_accept" {
		t.Fatalf("log %v", types)
	}
}
