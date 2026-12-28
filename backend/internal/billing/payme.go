package billing

import (
	"bytes"
	"context"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"
)

// Payme Merchant API (https://developer.help.paycom.uz/metody-merchant-api/): Payme calls this endpoint with
// JSON-RPC 2.0 requests authenticated by HTTP Basic "Paycom:<PAYME_MERCHANT_KEY>". Every answer is HTTP 200
// with either "result" or "error"; amounts are tiyin (1 so'm = 100 tiyin), times are Unix milliseconds. The
// account field is invoice_id (our invoice UUID).
//
// State machine of a transaction: CreateTransaction -> 1 (created) -> PerformTransaction -> 2 (performed), or
// CancelTransaction -> -1 (canceled before perform). A created transaction older than 12 hours is canceled with
// reason 4 when Payme touches it again. A performed one cannot be canceled (-31007): the paid period is
// already granted; refunds go through support.

// Payme error codes.
const (
	PaymeErrTransport      = -32300 // request is not POST
	PaymeErrParse          = -32700 // body is not JSON
	PaymeErrInvalidRequest = -32600 // missing / malformed fields
	PaymeErrMethod         = -32601 // unknown method
	PaymeErrAuth           = -32504 // insufficient privileges (bad Basic auth)
	PaymeErrSystem         = -32400 // internal error
	PaymeErrAmount         = -31001 // wrong amount
	PaymeErrTxnNotFound    = -31003 // transaction not found
	PaymeErrCannotCancel   = -31007 // performed, the service is delivered
	PaymeErrCannotPerform  = -31008 // state does not allow the operation (or timed out)
	PaymeErrInvoiceMissing = -31050 // account: invoice not found
	PaymeErrInvoicePaid    = -31051 // account: invoice is not payable (paid / void)
	PaymeErrInvoiceBusy    = -31099 // account: another transaction is pending on the invoice
)

// PaymeTxnTimeout is how long a created transaction may wait for PerformTransaction.
const PaymeTxnTimeout = 12 * time.Hour

// PaymeCancelTimeout is the cancel reason Payme defines for "transaction timed out".
const PaymeCancelTimeout = 4

const paymeMaxBody = 64 << 10

// Payme serves the Merchant API.
type Payme struct {
	Key    string // PAYME_MERCHANT_KEY
	Ledger Ledger
	Now    func() time.Time
}

type paymeMsg struct{ RU, UZ, EN string }

var paymeMessages = map[int]paymeMsg{
	PaymeErrTransport:      {"Метод запроса должен быть POST", "So'rov usuli POST bo'lishi kerak", "Request method must be POST"},
	PaymeErrParse:          {"Ошибка разбора JSON", "JSON xato", "JSON parse error"},
	PaymeErrInvalidRequest: {"Неверный запрос", "Noto'g'ri so'rov", "Invalid request"},
	PaymeErrMethod:         {"Метод не найден", "Metod topilmadi", "Method not found"},
	PaymeErrAuth:           {"Недостаточно привилегий", "Ruxsat yo'q", "Insufficient privileges"},
	PaymeErrSystem:         {"Системная ошибка", "Tizim xatosi", "System error"},
	PaymeErrAmount:         {"Неверная сумма", "Summa noto'g'ri", "Incorrect amount"},
	PaymeErrTxnNotFound:    {"Транзакция не найдена", "Tranzaksiya topilmadi", "Transaction not found"},
	PaymeErrCannotCancel:   {"Заказ выполнен, отмена невозможна", "Xizmat ko'rsatilgan, bekor qilib bo'lmaydi", "Order completed, cannot cancel"},
	PaymeErrCannotPerform:  {"Невозможно выполнить операцию", "Amalni bajarib bo'lmaydi", "Unable to perform operation"},
	PaymeErrInvoiceMissing: {"Счёт не найден", "Hisob-faktura topilmadi", "Invoice not found"},
	PaymeErrInvoicePaid:    {"Счёт уже оплачен или отменён", "Hisob-faktura to'langan yoki bekor qilingan", "Invoice already paid or void"},
	PaymeErrInvoiceBusy:    {"По счёту уже есть ожидающая транзакция", "Hisob-faktura bo'yicha boshqa tranzaksiya kutilmoqda", "Another transaction is pending for this invoice"},
}

type paymeError struct {
	Code    int               `json:"code"`
	Message map[string]string `json:"message"`
	Data    any               `json:"data,omitempty"`
}

type paymeResponse struct {
	JSONRPC string          `json:"jsonrpc"`
	ID      json.RawMessage `json:"id"`
	Result  any             `json:"result,omitempty"`
	Error   *paymeError     `json:"error,omitempty"`
}

type rpcErr struct {
	code int
	data any
}

func (e *rpcErr) Error() string { return "payme error " + strconv.Itoa(e.code) }

func perr(code int, data any) *rpcErr { return &rpcErr{code: code, data: data} }

func newPaymeError(e *rpcErr) *paymeError {
	m := paymeMessages[e.code]
	return &paymeError{Code: e.code, Message: map[string]string{"ru": m.RU, "uz": m.UZ, "en": m.EN}, Data: e.data}
}

func (p *Payme) now() time.Time {
	if p.Now != nil {
		return p.Now()
	}
	return time.Now()
}

// authorized checks "Authorization: Basic base64(Paycom:<key>)" in constant time.
func (p *Payme) authorized(r *http.Request) bool {
	if p.Key == "" {
		return false
	}
	h := r.Header.Get("Authorization")
	const prefix = "Basic "
	if len(h) <= len(prefix) || !strings.EqualFold(h[:len(prefix)], prefix) {
		return false
	}
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(h[len(prefix):]))
	if err != nil {
		return false
	}
	login, pass, ok := strings.Cut(string(raw), ":")
	if !ok {
		return false
	}
	okLogin := subtle.ConstantTimeCompare([]byte(login), []byte("Paycom")) == 1
	okPass := subtle.ConstantTimeCompare([]byte(pass), []byte(p.Key)) == 1
	return okLogin && okPass
}

func writePayme(w http.ResponseWriter, resp paymeResponse) {
	resp.JSONRPC = "2.0"
	if len(resp.ID) == 0 {
		resp.ID = json.RawMessage("null")
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(http.StatusOK)
	_ = json.NewEncoder(w).Encode(resp)
}

func (p *Payme) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writePayme(w, paymeResponse{Error: newPaymeError(perr(PaymeErrTransport, nil))})
		return
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, paymeMaxBody))
	var req struct {
		Method string          `json:"method"`
		Params json.RawMessage `json:"params"`
		ID     json.RawMessage `json:"id"`
	}
	if err == nil {
		dec := json.NewDecoder(bytes.NewReader(body))
		dec.UseNumber()
		err = dec.Decode(&req)
	}
	// Auth before anything else is revealed, but after parsing so the id can be echoed.
	if !p.authorized(r) {
		writePayme(w, paymeResponse{ID: req.ID, Error: newPaymeError(perr(PaymeErrAuth, nil))})
		return
	}
	if err != nil {
		writePayme(w, paymeResponse{ID: req.ID, Error: newPaymeError(perr(PaymeErrParse, nil))})
		return
	}
	result, rerr := p.dispatch(r.Context(), req.Method, req.Params, body)
	if rerr != nil {
		writePayme(w, paymeResponse{ID: req.ID, Error: newPaymeError(rerr)})
		return
	}
	writePayme(w, paymeResponse{ID: req.ID, Result: result})
}

// paymeParams is the union of the params of every method.
type paymeParams struct {
	ID      string         `json:"id"`
	Time    json.Number    `json:"time"`
	Amount  json.Number    `json:"amount"`
	Account map[string]any `json:"account"`
	Reason  json.Number    `json:"reason"`
	From    json.Number    `json:"from"`
	To      json.Number    `json:"to"`
}

func parseParams(raw json.RawMessage) (paymeParams, *rpcErr) {
	var pp paymeParams
	if len(raw) == 0 {
		return pp, perr(PaymeErrInvalidRequest, nil)
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	if err := dec.Decode(&pp); err != nil {
		return pp, perr(PaymeErrInvalidRequest, nil)
	}
	return pp, nil
}

// intParam parses a JSON integer; ok=false for a missing, fractional or out-of-range value.
func intParam(n json.Number) (int64, bool) {
	if n == "" {
		return 0, false
	}
	v, err := strconv.ParseInt(string(n), 10, 64)
	return v, err == nil
}

func (pp paymeParams) invoiceID() string {
	if pp.Account == nil {
		return ""
	}
	switch v := pp.Account["invoice_id"].(type) {
	case string:
		return strings.TrimSpace(v)
	case json.Number:
		return v.String()
	}
	return ""
}

func ms(t time.Time) int64 { return t.UnixMilli() }

func msPtr(t *time.Time) int64 {
	if t == nil {
		return 0
	}
	return t.UnixMilli()
}

func (p *Payme) dispatch(ctx context.Context, method string, raw json.RawMessage, body []byte) (any, *rpcErr) {
	switch method {
	case "CheckPerformTransaction":
		return p.checkPerform(ctx, raw)
	case "CreateTransaction":
		return p.create(ctx, raw, body)
	case "PerformTransaction":
		return p.perform(ctx, raw)
	case "CancelTransaction":
		return p.cancel(ctx, raw)
	case "CheckTransaction":
		return p.check(ctx, raw)
	case "GetStatement":
		return p.statement(ctx, raw)
	}
	return nil, perr(PaymeErrMethod, method)
}

func sysErr(op string, err error) *rpcErr {
	log.Printf("[billing] payme %s: %v", op, err)
	return perr(PaymeErrSystem, nil)
}

// payableInvoice runs the account and amount checks shared by CheckPerformTransaction and CreateTransaction.
func (p *Payme) payableInvoice(ctx context.Context, pp paymeParams) (Invoice, int64, *rpcErr) {
	amount, ok := intParam(pp.Amount)
	if !ok || amount <= 0 {
		return Invoice{}, 0, perr(PaymeErrAmount, nil)
	}
	id := pp.invoiceID()
	if id == "" {
		return Invoice{}, 0, perr(PaymeErrInvoiceMissing, "invoice_id")
	}
	inv, err := p.Ledger.InvoiceByID(ctx, id)
	if errors.Is(err, ErrNotFound) {
		return Invoice{}, 0, perr(PaymeErrInvoiceMissing, "invoice_id")
	}
	if err != nil {
		return Invoice{}, 0, sysErr("invoice", err)
	}
	if inv.Status != InvoiceOpen {
		return Invoice{}, 0, perr(PaymeErrInvoicePaid, "invoice_id")
	}
	if amount != inv.AmountUZS*100 {
		return Invoice{}, 0, perr(PaymeErrAmount, nil)
	}
	return inv, amount, nil
}

func (p *Payme) checkPerform(ctx context.Context, raw json.RawMessage) (any, *rpcErr) {
	pp, e := parseParams(raw)
	if e != nil {
		return nil, e
	}
	inv, _, e := p.payableInvoice(ctx, pp)
	if e != nil {
		return nil, e
	}
	if _, busy, err := p.Ledger.PendingPayment(ctx, ProviderPayme, inv.ID); err != nil {
		return nil, sysErr("pending", err)
	} else if busy {
		return nil, perr(PaymeErrInvoiceBusy, "invoice_id")
	}
	return map[string]any{"allow": true}, nil
}

// expireIfStale cancels a created transaction older than PaymeTxnTimeout; true when it did (or found it so).
func (p *Payme) expireIfStale(ctx context.Context, pay Payment) (bool, *rpcErr) {
	if pay.State != PaymentCreated || p.now().Sub(pay.CreatedAt) <= PaymeTxnTimeout {
		return false, nil
	}
	if _, err := p.Ledger.CancelPayment(ctx, pay.ID, p.now(), PaymeCancelTimeout); err != nil && !errors.Is(err, ErrStateConflict) {
		return false, sysErr("expire", err)
	}
	return true, nil
}

func createResult(pay Payment) map[string]any {
	return map[string]any{
		"create_time": ms(pay.CreatedAt),
		"transaction": strconv.FormatInt(pay.ID, 10),
		"state":       paymeState(pay.State),
	}
}

func (p *Payme) create(ctx context.Context, raw json.RawMessage, body []byte) (any, *rpcErr) {
	pp, e := parseParams(raw)
	if e != nil {
		return nil, e
	}
	pp.ID = strings.TrimSpace(pp.ID)
	ptime, okTime := intParam(pp.Time)
	if pp.ID == "" || len(pp.ID) > 200 || !okTime {
		return nil, perr(PaymeErrInvalidRequest, nil)
	}
	existing, err := p.Ledger.PaymentByTxn(ctx, ProviderPayme, pp.ID)
	switch {
	case err == nil:
		if existing.State != PaymentCreated {
			return nil, perr(PaymeErrCannotPerform, nil)
		}
		if stale, e := p.expireIfStale(ctx, existing); e != nil {
			return nil, e
		} else if stale {
			return nil, perr(PaymeErrCannotPerform, nil)
		}
		return createResult(existing), nil
	case !errors.Is(err, ErrNotFound):
		return nil, sysErr("lookup", err)
	}
	inv, _, e := p.payableInvoice(ctx, pp)
	if e != nil {
		return nil, e
	}
	if other, busy, err := p.Ledger.PendingPayment(ctx, ProviderPayme, inv.ID); err != nil {
		return nil, sysErr("pending", err)
	} else if busy && other.ProviderTxnID != pp.ID {
		// A stale one does not block a new attempt.
		if stale, e := p.expireIfStale(ctx, other); e != nil {
			return nil, e
		} else if !stale {
			return nil, perr(PaymeErrInvoiceBusy, "invoice_id")
		}
	}
	pay, _, err := p.Ledger.CreatePayment(ctx, Payment{
		Provider: ProviderPayme, ProviderTxnID: pp.ID, InvoiceID: inv.ID, TenantID: inv.TenantID,
		AmountUZS: inv.AmountUZS, ProviderTime: ptime, CreatedAt: p.now(),
	}, body)
	if err != nil {
		return nil, sysErr("create", err)
	}
	if pay.State != PaymentCreated { // lost a race against a cancel / perform of the same id
		return nil, perr(PaymeErrCannotPerform, nil)
	}
	return createResult(pay), nil
}

func (p *Payme) txn(ctx context.Context, raw json.RawMessage) (paymeParams, Payment, *rpcErr) {
	pp, e := parseParams(raw)
	if e != nil {
		return pp, Payment{}, e
	}
	pp.ID = strings.TrimSpace(pp.ID)
	if pp.ID == "" {
		return pp, Payment{}, perr(PaymeErrInvalidRequest, nil)
	}
	pay, err := p.Ledger.PaymentByTxn(ctx, ProviderPayme, pp.ID)
	if errors.Is(err, ErrNotFound) {
		return pp, Payment{}, perr(PaymeErrTxnNotFound, nil)
	}
	if err != nil {
		return pp, Payment{}, sysErr("lookup", err)
	}
	return pp, pay, nil
}

func performResult(pay Payment) map[string]any {
	return map[string]any{
		"transaction":  strconv.FormatInt(pay.ID, 10),
		"perform_time": msPtr(pay.PerformedAt),
		"state":        paymeState(pay.State),
	}
}

func (p *Payme) perform(ctx context.Context, raw json.RawMessage) (any, *rpcErr) {
	_, pay, e := p.txn(ctx, raw)
	if e != nil {
		return nil, e
	}
	switch pay.State {
	case PaymentPerformed:
		return performResult(pay), nil
	case PaymentCreated:
	default:
		return nil, perr(PaymeErrCannotPerform, nil)
	}
	if stale, e := p.expireIfStale(ctx, pay); e != nil {
		return nil, e
	} else if stale {
		return nil, perr(PaymeErrCannotPerform, nil)
	}
	done, err := p.Ledger.PerformPayment(ctx, pay.ID, p.now(), "payme")
	switch {
	case err == nil:
		return performResult(done), nil
	case errors.Is(err, ErrInvoiceNotPayable), errors.Is(err, ErrAmountMismatch), errors.Is(err, ErrStateConflict):
		return nil, perr(PaymeErrCannotPerform, nil)
	}
	return nil, sysErr("perform", err)
}

func cancelResult(pay Payment) map[string]any {
	return map[string]any{
		"transaction": strconv.FormatInt(pay.ID, 10),
		"cancel_time": msPtr(pay.CanceledAt),
		"state":       paymeState(pay.State),
	}
}

func (p *Payme) cancel(ctx context.Context, raw json.RawMessage) (any, *rpcErr) {
	pp, pay, e := p.txn(ctx, raw)
	if e != nil {
		return nil, e
	}
	switch pay.State {
	case PaymentCanceled, PaymentCanceledAfterPerform:
		return cancelResult(pay), nil
	case PaymentPerformed:
		return nil, perr(PaymeErrCannotCancel, nil)
	}
	reason, ok := intParam(pp.Reason)
	if !ok {
		return nil, perr(PaymeErrInvalidRequest, nil)
	}
	done, err := p.Ledger.CancelPayment(ctx, pay.ID, p.now(), int(reason))
	if errors.Is(err, ErrStateConflict) { // performed in between
		return nil, perr(PaymeErrCannotCancel, nil)
	}
	if err != nil {
		return nil, sysErr("cancel", err)
	}
	return cancelResult(done), nil
}

func checkResult(pay Payment) map[string]any {
	var reason any
	if pay.CancelReason != nil {
		reason = *pay.CancelReason
	}
	return map[string]any{
		"create_time":  ms(pay.CreatedAt),
		"perform_time": msPtr(pay.PerformedAt),
		"cancel_time":  msPtr(pay.CanceledAt),
		"transaction":  strconv.FormatInt(pay.ID, 10),
		"state":        paymeState(pay.State),
		"reason":       reason,
	}
}

func (p *Payme) check(ctx context.Context, raw json.RawMessage) (any, *rpcErr) {
	_, pay, e := p.txn(ctx, raw)
	if e != nil {
		return nil, e
	}
	return checkResult(pay), nil
}

func (p *Payme) statement(ctx context.Context, raw json.RawMessage) (any, *rpcErr) {
	pp, e := parseParams(raw)
	if e != nil {
		return nil, e
	}
	from, ok1 := intParam(pp.From)
	to, ok2 := intParam(pp.To)
	if !ok1 || !ok2 || from > to {
		return nil, perr(PaymeErrInvalidRequest, nil)
	}
	list, err := p.Ledger.PaymentsByProviderTime(ctx, ProviderPayme, from, to)
	if err != nil {
		return nil, sysErr("statement", err)
	}
	out := make([]map[string]any, 0, len(list))
	for _, pay := range list {
		row := checkResult(pay)
		row["id"] = pay.ProviderTxnID
		row["time"] = pay.ProviderTime
		row["amount"] = pay.AmountUZS * 100
		row["account"] = map[string]string{"invoice_id": pay.InvoiceID}
		row["receivers"] = nil
		out = append(out, row)
	}
	return map[string]any{"transactions": out}, nil
}
