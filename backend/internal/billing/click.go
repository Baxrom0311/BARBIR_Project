package billing

import (
	"crypto/md5"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log"
	"math"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

// Click SHOP API (https://docs.click.uz/en/?p=161): Click POSTs form-encoded Prepare (action=0) and Complete
// (action=1) requests; we answer JSON with an error code (0 = success). Requests are authenticated by
//
//	Prepare:  sign_string = md5(click_trans_id + service_id + SECRET_KEY + merchant_trans_id + amount + action + sign_time)
//	Complete: sign_string = md5(click_trans_id + service_id + SECRET_KEY + merchant_trans_id + merchant_prepare_id + amount + action + sign_time)
//
// merchant_trans_id is our invoice id, amount is so'm (may carry decimals, e.g. "149000.00"), and
// merchant_prepare_id / merchant_confirm_id are our payment row id. Both calls are idempotent by click_trans_id.

// Click error codes.
const (
	ClickOK             = 0
	ClickErrSign        = -1 // SIGN CHECK FAILED
	ClickErrAmount      = -2 // incorrect parameter amount
	ClickErrAction      = -3 // action not found
	ClickErrAlreadyPaid = -4 // already paid
	ClickErrNoOrder     = -5 // user / order does not exist
	ClickErrNoTxn       = -6 // transaction does not exist
	ClickErrUpdate      = -7 // failed to update user
	ClickErrRequest     = -8 // error in request from click
	ClickErrCanceled    = -9 // transaction cancelled
)

var clickNotes = map[int]string{
	ClickOK:             "Success",
	ClickErrSign:        "SIGN CHECK FAILED!",
	ClickErrAmount:      "Incorrect parameter amount",
	ClickErrAction:      "Action not found",
	ClickErrAlreadyPaid: "Already paid",
	ClickErrNoOrder:     "User does not exist",
	ClickErrNoTxn:       "Transaction does not exist",
	ClickErrUpdate:      "Failed to update user",
	ClickErrRequest:     "Error in request from click",
	ClickErrCanceled:    "Transaction cancelled",
}

const clickMaxBody = 16 << 10

// Click serves the SHOP API Prepare and Complete endpoints.
type Click struct {
	ServiceID string // CLICK_SERVICE_ID
	SecretKey string // CLICK_SECRET_KEY
	Ledger    Ledger
	Now       func() time.Time
}

func (c *Click) now() time.Time {
	if c.Now != nil {
		return c.Now()
	}
	return time.Now()
}

// ClickSign is the md5 sign_string; prepareID is empty for Prepare.
func ClickSign(clickTransID, serviceID, secret, merchantTransID, prepareID, amount, action, signTime string) string {
	sum := md5.Sum([]byte(clickTransID + serviceID + secret + merchantTransID + prepareID + amount + action + signTime))
	return hex.EncodeToString(sum[:])
}

type clickReq struct {
	ClickTransID    string
	ServiceID       string
	ClickPaydocID   string
	MerchantTransID string
	PrepareID       string
	Amount          string
	Action          string
	Error           string
	SignTime        string
	Sign            string
	form            url.Values
}

func parseClick(r *http.Request, w http.ResponseWriter) (clickReq, bool) {
	r.Body = http.MaxBytesReader(w, r.Body, clickMaxBody)
	if err := r.ParseForm(); err != nil {
		return clickReq{}, false
	}
	f := r.PostForm
	if len(f) == 0 { // some integrations send the parameters in the query string
		f = r.Form
	}
	g := func(k string) string { return strings.TrimSpace(f.Get(k)) }
	return clickReq{
		ClickTransID: g("click_trans_id"), ServiceID: g("service_id"), ClickPaydocID: g("click_paydoc_id"),
		MerchantTransID: g("merchant_trans_id"), PrepareID: g("merchant_prepare_id"), Amount: g("amount"),
		Action: g("action"), Error: g("error"), SignTime: g("sign_time"), Sign: g("sign_string"), form: f,
	}, true
}

func (q clickReq) raw() []byte {
	m := map[string]string{}
	for k := range q.form {
		if k == "sign_string" {
			continue
		}
		m[k] = q.form.Get(k)
	}
	b, err := json.Marshal(m)
	if err != nil {
		return []byte("{}")
	}
	return b
}

// clickAmount converts Click's so'm amount ("149000", "149000.00") to whole so'm; ok=false for anything that
// is not a whole, positive so'm amount.
func clickAmount(s string) (int64, bool) {
	f, err := strconv.ParseFloat(s, 64)
	if err != nil || f <= 0 || f > 1e15 || math.IsNaN(f) {
		return 0, false
	}
	tiyin := math.Round(f * 100)
	if math.Mod(tiyin, 100) != 0 {
		return 0, false
	}
	return int64(tiyin / 100), true
}

func writeClick(w http.ResponseWriter, body map[string]any, code int) {
	body["error"] = code
	body["error_note"] = clickNotes[code]
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(http.StatusOK)
	_ = json.NewEncoder(w).Encode(body)
}

func (c *Click) verify(q clickReq, prepareID string) bool {
	if q.Sign == "" || c.SecretKey == "" {
		return false
	}
	want := ClickSign(q.ClickTransID, q.ServiceID, c.SecretKey, q.MerchantTransID, prepareID, q.Amount, q.Action, q.SignTime)
	return subtle.ConstantTimeCompare([]byte(strings.ToLower(q.Sign)), []byte(want)) == 1
}

// common runs the checks shared by Prepare and Complete. code != 0 means answer with it.
func (c *Click) common(q clickReq, prepareID, action string) int {
	if q.ClickTransID == "" || q.ServiceID == "" || q.MerchantTransID == "" || q.Amount == "" || q.Action == "" || q.SignTime == "" {
		return ClickErrRequest
	}
	if !c.verify(q, prepareID) {
		return ClickErrSign
	}
	if q.ServiceID != c.ServiceID {
		return ClickErrRequest
	}
	if q.Action != action {
		return ClickErrAction
	}
	return ClickOK
}

// Prepare handles action=0: validate the invoice and amount, record the Click transaction (idempotent).
func (c *Click) Prepare(w http.ResponseWriter, r *http.Request) {
	q, ok := parseClick(r, w)
	resp := map[string]any{"click_trans_id": q.ClickTransID, "merchant_trans_id": q.MerchantTransID, "merchant_prepare_id": nil}
	if !ok {
		writeClick(w, resp, ClickErrRequest)
		return
	}
	if code := c.common(q, "", "0"); code != ClickOK {
		writeClick(w, resp, code)
		return
	}
	ctx := r.Context()
	inv, err := c.Ledger.InvoiceByID(ctx, q.MerchantTransID)
	if errors.Is(err, ErrNotFound) {
		writeClick(w, resp, ClickErrNoOrder)
		return
	}
	if err != nil {
		log.Printf("[billing] click prepare: invoice: %v", err)
		writeClick(w, resp, ClickErrUpdate)
		return
	}
	switch inv.Status {
	case InvoicePaid:
		writeClick(w, resp, ClickErrAlreadyPaid)
		return
	case InvoiceOpen:
	default:
		writeClick(w, resp, ClickErrNoOrder)
		return
	}
	amount, ok := clickAmount(q.Amount)
	if !ok || amount != inv.AmountUZS {
		writeClick(w, resp, ClickErrAmount)
		return
	}
	pay, _, err := c.Ledger.CreatePayment(ctx, Payment{
		Provider: ProviderClick, ProviderTxnID: q.ClickTransID, InvoiceID: inv.ID, TenantID: inv.TenantID,
		AmountUZS: inv.AmountUZS, ProviderTime: c.now().UnixMilli(), CreatedAt: c.now(),
	}, q.raw())
	if err != nil {
		log.Printf("[billing] click prepare: create: %v", err)
		writeClick(w, resp, ClickErrUpdate)
		return
	}
	if pay.InvoiceID != inv.ID {
		writeClick(w, resp, ClickErrRequest)
		return
	}
	switch pay.State {
	case PaymentPerformed:
		writeClick(w, resp, ClickErrAlreadyPaid)
		return
	case PaymentCanceled, PaymentCanceledAfterPerform:
		writeClick(w, resp, ClickErrCanceled)
		return
	}
	resp["merchant_prepare_id"] = pay.ID
	writeClick(w, resp, ClickOK)
}

// Complete handles action=1: perform the prepared payment, or cancel it when Click reports an error (< 0).
func (c *Click) Complete(w http.ResponseWriter, r *http.Request) {
	q, ok := parseClick(r, w)
	resp := map[string]any{"click_trans_id": q.ClickTransID, "merchant_trans_id": q.MerchantTransID, "merchant_confirm_id": nil}
	if !ok {
		writeClick(w, resp, ClickErrRequest)
		return
	}
	if q.PrepareID == "" {
		writeClick(w, resp, ClickErrRequest)
		return
	}
	if code := c.common(q, q.PrepareID, "1"); code != ClickOK {
		writeClick(w, resp, code)
		return
	}
	ctx := r.Context()
	inv, err := c.Ledger.InvoiceByID(ctx, q.MerchantTransID)
	if errors.Is(err, ErrNotFound) {
		writeClick(w, resp, ClickErrNoOrder)
		return
	}
	if err != nil {
		log.Printf("[billing] click complete: invoice: %v", err)
		writeClick(w, resp, ClickErrUpdate)
		return
	}
	pay, err := c.Ledger.PaymentByTxn(ctx, ProviderClick, q.ClickTransID)
	if errors.Is(err, ErrNotFound) || (err == nil && (strconv.FormatInt(pay.ID, 10) != q.PrepareID || pay.InvoiceID != inv.ID)) {
		writeClick(w, resp, ClickErrNoTxn)
		return
	}
	if err != nil {
		log.Printf("[billing] click complete: lookup: %v", err)
		writeClick(w, resp, ClickErrUpdate)
		return
	}
	switch pay.State {
	case PaymentPerformed:
		resp["merchant_confirm_id"] = pay.ID
		writeClick(w, resp, ClickErrAlreadyPaid)
		return
	case PaymentCanceled, PaymentCanceledAfterPerform:
		writeClick(w, resp, ClickErrCanceled)
		return
	}
	amount, ok := clickAmount(q.Amount)
	if !ok || amount != pay.AmountUZS {
		writeClick(w, resp, ClickErrAmount)
		return
	}
	// Click reports a failed payment (e.g. -5017 insufficient funds): cancel ours.
	if e, err := strconv.Atoi(q.Error); err == nil && e < 0 {
		if _, err := c.Ledger.CancelPayment(ctx, pay.ID, c.now(), e); err != nil && !errors.Is(err, ErrStateConflict) {
			log.Printf("[billing] click complete: cancel: %v", err)
			writeClick(w, resp, ClickErrUpdate)
			return
		}
		writeClick(w, resp, ClickErrCanceled)
		return
	}
	if inv.Status == InvoicePaid {
		// paid meanwhile by another payment: refuse (Click reverses this one) and close ours
		_, _ = c.Ledger.CancelPayment(ctx, pay.ID, c.now(), ClickErrAlreadyPaid)
		writeClick(w, resp, ClickErrAlreadyPaid)
		return
	}
	done, err := c.Ledger.PerformPayment(ctx, pay.ID, c.now(), "click")
	switch {
	case err == nil:
		resp["merchant_confirm_id"] = done.ID
		writeClick(w, resp, ClickOK)
	case errors.Is(err, ErrInvoiceNotPayable):
		_, _ = c.Ledger.CancelPayment(ctx, pay.ID, c.now(), ClickErrAlreadyPaid)
		writeClick(w, resp, ClickErrAlreadyPaid)
	case errors.Is(err, ErrAmountMismatch):
		writeClick(w, resp, ClickErrAmount)
	case errors.Is(err, ErrStateConflict):
		writeClick(w, resp, ClickErrCanceled)
	default:
		log.Printf("[billing] click complete: perform: %v", err)
		writeClick(w, resp, ClickErrUpdate)
	}
}
