package billing

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"strings"
	"testing"
	"time"
)

const (
	clickSecret  = "click-secret-key"
	clickService = "30067"
)

type clickEnv struct {
	c   *Click
	led *memLedger
}

func newClickEnv() *clickEnv {
	now := time.Date(2027, 2, 1, 9, 0, 0, 0, time.UTC)
	led := newMem(
		Invoice{ID: invOpenID, TenantID: "shop-a", Status: InvoiceOpen, AmountUZS: 149000, PeriodMonths: 1},
		Invoice{ID: invPaidID, TenantID: "shop-a", Status: InvoicePaid, AmountUZS: 149000, PeriodMonths: 1},
	)
	return &clickEnv{led: led, c: &Click{ServiceID: clickService, SecretKey: clickSecret, Ledger: led, Now: func() time.Time { return now }}}
}

// clickForm builds a signed request the way Click documents it.
func clickForm(clickTrans, invoice, prepareID, amount, action, errCode string) url.Values {
	signTime := "2027-02-01 14:00:00"
	f := url.Values{
		"click_trans_id": {clickTrans}, "service_id": {clickService}, "click_paydoc_id": {"1" + clickTrans},
		"merchant_trans_id": {invoice}, "amount": {amount}, "action": {action}, "error": {errCode},
		"error_note": {"Success"}, "sign_time": {signTime},
	}
	if prepareID != "" {
		f.Set("merchant_prepare_id", prepareID)
	}
	f.Set("sign_string", ClickSign(clickTrans, clickService, clickSecret, invoice, prepareID, amount, action, signTime))
	return f
}

func (e *clickEnv) post(t *testing.T, complete bool, f url.Values) map[string]any {
	t.Helper()
	req := httptest.NewRequest(http.MethodPost, "/x", strings.NewReader(f.Encode()))
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	rec := httptest.NewRecorder()
	if complete {
		e.c.Complete(rec, req)
	} else {
		e.c.Prepare(rec, req)
	}
	if rec.Code != http.StatusOK {
		t.Fatalf("status %d", rec.Code)
	}
	var out map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil {
		t.Fatalf("json %s: %v", rec.Body, err)
	}
	return out
}

func clickCode(t *testing.T, out map[string]any, want int) {
	t.Helper()
	if num(out["error"]) != int64(want) || out["error_note"] == "" {
		t.Fatalf("want error %d, got %+v", want, out)
	}
}

func TestClickSignMatchesDocumentedFormula(t *testing.T) {
	// md5("123" + "30067" + "secret" + "inv" + "" + "1000" + "0" + "2027-02-01 14:00:00")
	got := ClickSign("123", "30067", "secret", "inv", "", "1000", "0", "2027-02-01 14:00:00")
	if len(got) != 32 || got != strings.ToLower(got) {
		t.Fatalf("md5 hex: %s", got)
	}
	if got != ClickSign("123", "30067secret", "", "inv", "", "1000", "0", "2027-02-01 14:00:00") {
		t.Fatal("sign must be a plain concatenation")
	}
	if got == ClickSign("123", "30067", "secret", "inv", "9", "1000", "0", "2027-02-01 14:00:00") {
		t.Fatal("prepare id must be part of the complete sign")
	}
	// known vector: md5 of the empty string
	if ClickSign("", "", "", "", "", "", "", "") != "d41d8cd98f00b204e9800998ecf8427e" {
		t.Fatal("md5 vector")
	}
}

func TestClickPrepareCompleteFlow(t *testing.T) {
	e := newClickEnv()
	out := e.post(t, false, clickForm("555", invOpenID, "", "149000", "0", "0"))
	clickCode(t, out, ClickOK)
	if out["click_trans_id"] != "555" || out["merchant_trans_id"] != invOpenID {
		t.Fatalf("echo: %+v", out)
	}
	prep := strconv.FormatInt(num(out["merchant_prepare_id"]), 10)
	// prepare is idempotent: same prepare id, one payment
	again := e.post(t, false, clickForm("555", invOpenID, "", "149000", "0", "0"))
	clickCode(t, again, ClickOK)
	if strconv.FormatInt(num(again["merchant_prepare_id"]), 10) != prep || len(e.led.payments) != 1 {
		t.Fatalf("repeat prepare: %+v", again)
	}
	// decimals as Click may send them
	done := e.post(t, true, clickForm("555", invOpenID, prep, "149000.00", "1", "0"))
	clickCode(t, done, ClickOK)
	if strconv.FormatInt(num(done["merchant_confirm_id"]), 10) != prep {
		t.Fatalf("confirm id: %+v", done)
	}
	if inv, _ := e.led.InvoiceByID(context.Background(), invOpenID); inv.Status != InvoicePaid {
		t.Fatalf("invoice: %+v", inv)
	}
	// repeated complete: already paid, nothing performed twice
	rep := e.post(t, true, clickForm("555", invOpenID, prep, "149000.00", "1", "0"))
	clickCode(t, rep, ClickErrAlreadyPaid)
	if len(e.led.paid) != 1 {
		t.Fatalf("paid %d times", len(e.led.paid))
	}
	// a new prepare on the paid invoice
	clickCode(t, e.post(t, false, clickForm("556", invOpenID, "", "149000", "0", "0")), ClickErrAlreadyPaid)
}

func TestClickPrepareErrors(t *testing.T) {
	e := newClickEnv()
	bad := clickForm("1", invOpenID, "", "149000", "0", "0")
	bad.Set("sign_string", "00000000000000000000000000000000")
	clickCode(t, e.post(t, false, bad), ClickErrSign)

	tampered := clickForm("1", invOpenID, "", "149000", "0", "0")
	tampered.Set("amount", "1") // signed for 149000
	clickCode(t, e.post(t, false, tampered), ClickErrSign)

	clickCode(t, e.post(t, false, clickForm("1", invOpenID, "", "149000", "1", "0")), ClickErrAction)
	clickCode(t, e.post(t, false, clickForm("1", invOpenID, "", "100", "0", "0")), ClickErrAmount)
	clickCode(t, e.post(t, false, clickForm("1", invOpenID, "", "149000.50", "0", "0")), ClickErrAmount)
	clickCode(t, e.post(t, false, clickForm("1", invOpenID, "", "abc", "0", "0")), ClickErrAmount)
	clickCode(t, e.post(t, false, clickForm("1", "0190a0b2-0000-7000-8000-00000000ffff", "", "149000", "0", "0")), ClickErrNoOrder)
	clickCode(t, e.post(t, false, clickForm("1", invPaidID, "", "149000", "0", "0")), ClickErrAlreadyPaid)

	missing := clickForm("1", invOpenID, "", "149000", "0", "0")
	missing.Del("sign_time")
	clickCode(t, e.post(t, false, missing), ClickErrRequest)

	// another service id, correctly signed: refused
	other := url.Values{"click_trans_id": {"9"}, "service_id": {"99999"}, "merchant_trans_id": {invOpenID}, "amount": {"149000"}, "action": {"0"}, "sign_time": {"t"}}
	other.Set("sign_string", ClickSign("9", "99999", clickSecret, invOpenID, "", "149000", "0", "t"))
	clickCode(t, e.post(t, false, other), ClickErrRequest)

	if len(e.led.payments) != 0 {
		t.Fatalf("no payment on refused prepares: %d", len(e.led.payments))
	}
}

func TestClickCompleteErrors(t *testing.T) {
	e := newClickEnv()
	out := e.post(t, false, clickForm("700", invOpenID, "", "149000", "0", "0"))
	prep := strconv.FormatInt(num(out["merchant_prepare_id"]), 10)

	clickCode(t, e.post(t, true, clickForm("700", invOpenID, "", "149000", "1", "0")), ClickErrRequest)     // no prepare id
	clickCode(t, e.post(t, true, clickForm("700", invOpenID, "424242", "149000", "1", "0")), ClickErrNoTxn) // wrong prepare id
	clickCode(t, e.post(t, true, clickForm("701", invOpenID, prep, "149000", "1", "0")), ClickErrNoTxn)     // unknown click txn
	clickCode(t, e.post(t, true, clickForm("700", invOpenID, prep, "149000", "0", "0")), ClickErrAction)
	clickCode(t, e.post(t, true, clickForm("700", invOpenID, prep, "1000", "1", "0")), ClickErrAmount)
	// prepare id is signed: a sign made without it fails
	unsigned := clickForm("700", invOpenID, prep, "149000", "1", "0")
	unsigned.Set("sign_string", ClickSign("700", clickService, clickSecret, invOpenID, "", "149000", "1", "2027-02-01 14:00:00"))
	clickCode(t, e.post(t, true, unsigned), ClickErrSign)
	if inv, _ := e.led.InvoiceByID(context.Background(), invOpenID); inv.Status != InvoiceOpen {
		t.Fatal("no error path may pay the invoice")
	}

	// Click reports a failure (insufficient funds): our payment is canceled, answer -9
	clickCode(t, e.post(t, true, clickForm("700", invOpenID, prep, "149000", "1", "-5017")), ClickErrCanceled)
	if p, _ := e.led.PaymentByTxn(context.Background(), ProviderClick, "700"); p.State != PaymentCanceled || p.CancelReason == nil || *p.CancelReason != -5017 {
		t.Fatalf("canceled payment: %+v", p)
	}
	// completing it afterwards: cancelled
	clickCode(t, e.post(t, true, clickForm("700", invOpenID, prep, "149000", "1", "0")), ClickErrCanceled)
	// prepare again with the same click txn: cancelled
	clickCode(t, e.post(t, false, clickForm("700", invOpenID, "", "149000", "0", "0")), ClickErrCanceled)
}

func TestClickCompleteOnInvoicePaidElsewhere(t *testing.T) {
	e := newClickEnv()
	a := e.post(t, false, clickForm("801", invOpenID, "", "149000", "0", "0"))
	b := e.post(t, false, clickForm("802", invOpenID, "", "149000", "0", "0"))
	pa := strconv.FormatInt(num(a["merchant_prepare_id"]), 10)
	pb := strconv.FormatInt(num(b["merchant_prepare_id"]), 10)
	clickCode(t, e.post(t, true, clickForm("801", invOpenID, pa, "149000", "1", "0")), ClickOK)
	// the second prepared payment cannot pay the same invoice again
	clickCode(t, e.post(t, true, clickForm("802", invOpenID, pb, "149000", "1", "0")), ClickErrAlreadyPaid)
	if p, _ := e.led.PaymentByTxn(context.Background(), ProviderClick, "802"); p.State != PaymentCanceled {
		t.Fatalf("second payment must be canceled: %s", p.State)
	}
	if len(e.led.paid) != 1 {
		t.Fatalf("paid %d times", len(e.led.paid))
	}
}

func TestClickAmountParsing(t *testing.T) {
	for in, want := range map[string]int64{"149000": 149000, "149000.00": 149000, "149000.0": 149000, "1": 1} {
		if got, ok := clickAmount(in); !ok || got != want {
			t.Errorf("%q -> %d %v", in, got, ok)
		}
	}
	for _, in := range []string{"", "0", "-5", "1.5", "149000.01", "NaN", "1e300", "x"} {
		if _, ok := clickAmount(in); ok {
			t.Errorf("%q must be refused", in)
		}
	}
}
