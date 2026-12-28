package billing

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

const (
	paymeKey  = "test-merchant-key-123"
	invOpenID = "0190a0b2-0000-7000-8000-000000000001"
	invPaidID = "0190a0b2-0000-7000-8000-000000000002"
)

type paymeEnv struct {
	p   *Payme
	led *memLedger
	now *time.Time
}

func newPaymeEnv() *paymeEnv {
	now := time.Date(2027, 2, 1, 9, 0, 0, 0, time.UTC)
	led := newMem(
		Invoice{ID: invOpenID, Number: "BB-2027-000001", TenantID: "shop-a", Status: InvoiceOpen, AmountUZS: 149000, PeriodMonths: 1},
		Invoice{ID: invPaidID, Number: "BB-2027-000002", TenantID: "shop-a", Status: InvoicePaid, AmountUZS: 149000, PeriodMonths: 1},
	)
	e := &paymeEnv{led: led, now: &now}
	e.p = &Payme{Key: paymeKey, Ledger: led, Now: func() time.Time { return *e.now }}
	return e
}

type rpcOut struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id"`
	Result  map[string]any  `json:"result"`
	Error   *struct {
		Code    int               `json:"code"`
		Message map[string]string `json:"message"`
		Data    any               `json:"data"`
	} `json:"error"`
}

func basic(login, pass string) string {
	return "Basic " + base64.StdEncoding.EncodeToString([]byte(login+":"+pass))
}

func (e *paymeEnv) raw(t *testing.T, method, auth, body string) rpcOut {
	t.Helper()
	req := httptest.NewRequest(method, "/api/v1/billing/payme", strings.NewReader(body))
	if auth != "" {
		req.Header.Set("Authorization", auth)
	}
	rec := httptest.NewRecorder()
	e.p.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("Payme must always get HTTP 200, got %d", rec.Code)
	}
	var out rpcOut
	if err := json.Unmarshal(rec.Body.Bytes(), &out); err != nil {
		t.Fatalf("bad json %s: %v", rec.Body, err)
	}
	return out
}

func (e *paymeEnv) call(t *testing.T, method string, params map[string]any) rpcOut {
	t.Helper()
	b, _ := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": 77, "method": method, "params": params})
	return e.raw(t, http.MethodPost, basic("Paycom", paymeKey), string(b))
}

func wantErr(t *testing.T, out rpcOut, code int) {
	t.Helper()
	if out.Error == nil || out.Error.Code != code {
		t.Fatalf("want error %d, got %+v / %+v", code, out.Error, out.Result)
	}
	for _, l := range []string{"ru", "uz", "en"} {
		if out.Error.Message[l] == "" {
			t.Fatalf("error %d has no %s message", code, l)
		}
	}
}

func wantOK(t *testing.T, out rpcOut) map[string]any {
	t.Helper()
	if out.Error != nil {
		t.Fatalf("unexpected error %+v", out.Error)
	}
	if string(out.ID) != "77" || out.JSONRPC != "2.0" {
		t.Fatalf("id / jsonrpc not echoed: %s %s", out.ID, out.JSONRPC)
	}
	return out.Result
}

func acct(id string) map[string]any { return map[string]any{"invoice_id": id} }

func num(v any) int64 {
	f, _ := v.(float64)
	return int64(f)
}

func TestPaymeAuth(t *testing.T) {
	e := newPaymeEnv()
	body := `{"id":5,"method":"CheckPerformTransaction","params":{"amount":14900000,"account":{"invoice_id":"` + invOpenID + `"}}}`
	for _, auth := range []string{"", basic("Paycom", "wrong"), basic("Other", paymeKey), "Bearer " + paymeKey, "Basic !!!"} {
		out := e.raw(t, http.MethodPost, auth, body)
		wantErr(t, out, PaymeErrAuth)
		if string(out.ID) != "5" {
			t.Fatalf("id must be echoed on auth errors: %s", out.ID)
		}
	}
	// an unset key never authorizes, even an empty password
	e.p.Key = ""
	wantErr(t, e.raw(t, http.MethodPost, basic("Paycom", ""), body), PaymeErrAuth)
}

func TestPaymeTransportAndParseErrors(t *testing.T) {
	e := newPaymeEnv()
	wantErr(t, e.raw(t, http.MethodGet, basic("Paycom", paymeKey), ""), PaymeErrTransport)
	wantErr(t, e.raw(t, http.MethodPost, basic("Paycom", paymeKey), "{not json"), PaymeErrParse)
	wantErr(t, e.call(t, "NoSuchMethod", map[string]any{}), PaymeErrMethod)
	wantErr(t, e.raw(t, http.MethodPost, basic("Paycom", paymeKey), `{"id":1,"method":"CheckTransaction"}`), PaymeErrInvalidRequest)
}

func TestPaymeCheckPerformTransaction(t *testing.T) {
	e := newPaymeEnv()
	res := wantOK(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900000, "account": acct(invOpenID)}))
	if res["allow"] != true {
		t.Fatalf("allow: %+v", res)
	}
	wantErr(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900001, "account": acct(invOpenID)}), PaymeErrAmount)
	wantErr(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 149000, "account": acct(invOpenID)}), PaymeErrAmount) // so'm instead of tiyin
	wantErr(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900000, "account": acct("0190a0b2-0000-7000-8000-00000000ffff")}), PaymeErrInvoiceMissing)
	wantErr(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900000, "account": map[string]any{}}), PaymeErrInvoiceMissing)
	out := e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900000, "account": acct(invPaidID)})
	wantErr(t, out, PaymeErrInvoicePaid)
	if out.Error.Data != "invoice_id" {
		t.Fatalf("account errors name the field: %v", out.Error.Data)
	}
}

func TestPaymeFullFlow(t *testing.T) {
	e := newPaymeEnv()
	ptime := e.now.UnixMilli()
	create := map[string]any{"id": "5305e3bab097f420a62ced0b", "time": ptime, "amount": 14900000, "account": acct(invOpenID)}
	res := wantOK(t, e.call(t, "CreateTransaction", create))
	if num(res["state"]) != 1 || res["transaction"] == "" || num(res["create_time"]) != e.now.UnixMilli() {
		t.Fatalf("create: %+v", res)
	}
	txn := res["transaction"]
	// idempotent repeat: same answer, no second payment
	again := wantOK(t, e.call(t, "CreateTransaction", create))
	if again["transaction"] != txn || num(again["create_time"]) != num(res["create_time"]) || len(e.led.payments) != 1 {
		t.Fatalf("repeat create: %+v (%d payments)", again, len(e.led.payments))
	}
	// another transaction on the same invoice while this one is pending: busy
	other := map[string]any{"id": "other-txn", "time": ptime, "amount": 14900000, "account": acct(invOpenID)}
	wantErr(t, e.call(t, "CreateTransaction", other), PaymeErrInvoiceBusy)
	wantErr(t, e.call(t, "CheckPerformTransaction", map[string]any{"amount": 14900000, "account": acct(invOpenID)}), PaymeErrInvoiceBusy)

	chk := wantOK(t, e.call(t, "CheckTransaction", map[string]any{"id": "5305e3bab097f420a62ced0b"}))
	if num(chk["state"]) != 1 || num(chk["perform_time"]) != 0 || num(chk["cancel_time"]) != 0 || chk["reason"] != nil {
		t.Fatalf("check created: %+v", chk)
	}

	*e.now = e.now.Add(time.Minute)
	perf := wantOK(t, e.call(t, "PerformTransaction", map[string]any{"id": "5305e3bab097f420a62ced0b"}))
	if num(perf["state"]) != 2 || perf["transaction"] != txn || num(perf["perform_time"]) != e.now.UnixMilli() {
		t.Fatalf("perform: %+v", perf)
	}
	if inv, _ := e.led.InvoiceByID(context.Background(), invOpenID); inv.Status != InvoicePaid || len(e.led.paid) != 1 {
		t.Fatalf("invoice not paid: %+v", inv)
	}
	// repeated perform: same result, invoice paid once
	*e.now = e.now.Add(time.Minute)
	perf2 := wantOK(t, e.call(t, "PerformTransaction", map[string]any{"id": "5305e3bab097f420a62ced0b"}))
	if num(perf2["perform_time"]) != num(perf["perform_time"]) || len(e.led.paid) != 1 {
		t.Fatalf("repeat perform: %+v paid=%d", perf2, len(e.led.paid))
	}
	// a performed transaction cannot be canceled (the period is delivered)
	wantErr(t, e.call(t, "CancelTransaction", map[string]any{"id": "5305e3bab097f420a62ced0b", "reason": 5}), PaymeErrCannotCancel)
	// CreateTransaction with the same id after perform: state does not allow it
	wantErr(t, e.call(t, "CreateTransaction", create), PaymeErrCannotPerform)
	// a new transaction on the paid invoice: not payable
	wantErr(t, e.call(t, "CreateTransaction", other), PaymeErrInvoicePaid)

	chk = wantOK(t, e.call(t, "CheckTransaction", map[string]any{"id": "5305e3bab097f420a62ced0b"}))
	if num(chk["state"]) != 2 || num(chk["perform_time"]) == 0 {
		t.Fatalf("check performed: %+v", chk)
	}
	wantErr(t, e.call(t, "CheckTransaction", map[string]any{"id": "nope"}), PaymeErrTxnNotFound)
	wantErr(t, e.call(t, "PerformTransaction", map[string]any{"id": "nope"}), PaymeErrTxnNotFound)
	wantErr(t, e.call(t, "CancelTransaction", map[string]any{"id": "nope", "reason": 1}), PaymeErrTxnNotFound)
}

func TestPaymeCancelBeforePerform(t *testing.T) {
	e := newPaymeEnv()
	create := map[string]any{"id": "t-cancel", "time": e.now.UnixMilli(), "amount": 14900000, "account": acct(invOpenID)}
	wantOK(t, e.call(t, "CreateTransaction", create))
	*e.now = e.now.Add(time.Minute)
	c := wantOK(t, e.call(t, "CancelTransaction", map[string]any{"id": "t-cancel", "reason": 3}))
	if num(c["state"]) != -1 || num(c["cancel_time"]) != e.now.UnixMilli() {
		t.Fatalf("cancel: %+v", c)
	}
	// repeat cancel: same answer
	*e.now = e.now.Add(time.Minute)
	c2 := wantOK(t, e.call(t, "CancelTransaction", map[string]any{"id": "t-cancel", "reason": 3}))
	if num(c2["cancel_time"]) != num(c["cancel_time"]) || num(c2["state"]) != -1 {
		t.Fatalf("repeat cancel: %+v", c2)
	}
	chk := wantOK(t, e.call(t, "CheckTransaction", map[string]any{"id": "t-cancel"}))
	if num(chk["state"]) != -1 || num(chk["reason"]) != 3 {
		t.Fatalf("check canceled: %+v", chk)
	}
	// a canceled transaction cannot be performed, the invoice stays open and is free for a new attempt
	wantErr(t, e.call(t, "PerformTransaction", map[string]any{"id": "t-cancel"}), PaymeErrCannotPerform)
	if inv, _ := e.led.InvoiceByID(context.Background(), invOpenID); inv.Status != InvoiceOpen {
		t.Fatalf("invoice must stay open: %s", inv.Status)
	}
	wantOK(t, e.call(t, "CreateTransaction", map[string]any{"id": "t-new", "time": e.now.UnixMilli(), "amount": 14900000, "account": acct(invOpenID)}))
	// cancel without a reason is malformed
	wantErr(t, e.call(t, "CancelTransaction", map[string]any{"id": "t-new"}), PaymeErrInvalidRequest)
}

func TestPaymeTimeout(t *testing.T) {
	e := newPaymeEnv()
	create := map[string]any{"id": "t-old", "time": e.now.UnixMilli(), "amount": 14900000, "account": acct(invOpenID)}
	wantOK(t, e.call(t, "CreateTransaction", create))
	*e.now = e.now.Add(PaymeTxnTimeout + time.Second)
	// perform after 12h: canceled with reason 4, error -31008
	wantErr(t, e.call(t, "PerformTransaction", map[string]any{"id": "t-old"}), PaymeErrCannotPerform)
	chk := wantOK(t, e.call(t, "CheckTransaction", map[string]any{"id": "t-old"}))
	if num(chk["state"]) != -1 || num(chk["reason"]) != PaymeCancelTimeout {
		t.Fatalf("timed out transaction: %+v", chk)
	}
	// repeated create of the timed-out id: -31008
	wantErr(t, e.call(t, "CreateTransaction", create), PaymeErrCannotPerform)

	// a stale pending transaction does not block a new one on the same invoice
	e2 := newPaymeEnv()
	wantOK(t, e2.call(t, "CreateTransaction", map[string]any{"id": "stale", "time": e2.now.UnixMilli(), "amount": 14900000, "account": acct(invOpenID)}))
	*e2.now = e2.now.Add(PaymeTxnTimeout + time.Minute)
	wantOK(t, e2.call(t, "CreateTransaction", map[string]any{"id": "fresh", "time": e2.now.UnixMilli(), "amount": 14900000, "account": acct(invOpenID)}))
	if p, _ := e2.led.PaymentByTxn(context.Background(), ProviderPayme, "stale"); p.State != PaymentCanceled {
		t.Fatalf("stale transaction must be canceled: %s", p.State)
	}
}

func TestPaymeCreateValidation(t *testing.T) {
	e := newPaymeEnv()
	wantErr(t, e.call(t, "CreateTransaction", map[string]any{"time": 1, "amount": 14900000, "account": acct(invOpenID)}), PaymeErrInvalidRequest)
	wantErr(t, e.call(t, "CreateTransaction", map[string]any{"id": "x", "amount": 14900000, "account": acct(invOpenID)}), PaymeErrInvalidRequest)
	wantErr(t, e.call(t, "CreateTransaction", map[string]any{"id": "x", "time": 1, "amount": 100, "account": acct(invOpenID)}), PaymeErrAmount)
	wantErr(t, e.call(t, "CreateTransaction", map[string]any{"id": "x", "time": 1, "amount": 14900000, "account": acct("bad")}), PaymeErrInvoiceMissing)
	if len(e.led.payments) != 0 {
		t.Fatalf("no payment on a refused create: %d", len(e.led.payments))
	}
}

func TestPaymeGetStatement(t *testing.T) {
	e := newPaymeEnv()
	t0 := e.now.UnixMilli()
	wantOK(t, e.call(t, "CreateTransaction", map[string]any{"id": "s1", "time": t0, "amount": 14900000, "account": acct(invOpenID)}))
	wantOK(t, e.call(t, "PerformTransaction", map[string]any{"id": "s1"}))
	res := wantOK(t, e.call(t, "GetStatement", map[string]any{"from": t0 - 1000, "to": t0 + 1000}))
	list, _ := res["transactions"].([]any)
	if len(list) != 1 {
		t.Fatalf("statement: %+v", res)
	}
	row := list[0].(map[string]any)
	acc, _ := row["account"].(map[string]any)
	if row["id"] != "s1" || num(row["time"]) != t0 || num(row["amount"]) != 14900000 || num(row["state"]) != 2 ||
		acc["invoice_id"] != invOpenID || row["transaction"] == "" || num(row["perform_time"]) == 0 {
		t.Fatalf("statement row: %+v", row)
	}
	if _, ok := row["receivers"]; !ok {
		t.Fatal("receivers key expected (null)")
	}
	empty := wantOK(t, e.call(t, "GetStatement", map[string]any{"from": t0 + 5000, "to": t0 + 9000}))
	if l, _ := empty["transactions"].([]any); len(l) != 0 {
		t.Fatalf("outside the window: %+v", empty)
	}
	wantErr(t, e.call(t, "GetStatement", map[string]any{"from": 10, "to": 5}), PaymeErrInvalidRequest)
}
