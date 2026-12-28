package billing

import (
	"context"
	"sort"
	"sync"
	"time"
)

// memLedger is an in-memory Ledger with the store's semantics (idempotent create, perform / cancel only from
// 'created', one performed payment per invoice).
type memLedger struct {
	mu       sync.Mutex
	invoices map[string]*Invoice
	payments []*Payment
	nextID   int64
	paid     []string // invoice ids in perform order
}

func newMem(invs ...Invoice) *memLedger {
	m := &memLedger{invoices: map[string]*Invoice{}, nextID: 1000}
	for i := range invs {
		inv := invs[i]
		m.invoices[inv.ID] = &inv
	}
	return m
}

func (m *memLedger) InvoiceByID(_ context.Context, id string) (Invoice, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if inv, ok := m.invoices[id]; ok {
		return *inv, nil
	}
	return Invoice{}, ErrNotFound
}

func (m *memLedger) find(provider, txn string) *Payment {
	for _, p := range m.payments {
		if p.Provider == provider && p.ProviderTxnID == txn {
			return p
		}
	}
	return nil
}

func (m *memLedger) byID(id int64) *Payment {
	for _, p := range m.payments {
		if p.ID == id {
			return p
		}
	}
	return nil
}

func (m *memLedger) PaymentByTxn(_ context.Context, provider, txnID string) (Payment, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if p := m.find(provider, txnID); p != nil {
		return *p, nil
	}
	return Payment{}, ErrNotFound
}

func (m *memLedger) PendingPayment(_ context.Context, provider, invoiceID string) (Payment, bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, p := range m.payments {
		if p.Provider == provider && p.InvoiceID == invoiceID && p.State == PaymentCreated {
			return *p, true, nil
		}
	}
	return Payment{}, false, nil
}

func (m *memLedger) CreatePayment(_ context.Context, p Payment, _ []byte) (Payment, bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if ex := m.find(p.Provider, p.ProviderTxnID); ex != nil {
		return *ex, false, nil
	}
	m.nextID++
	p.ID, p.State = m.nextID, PaymentCreated
	cp := p
	m.payments = append(m.payments, &cp)
	return cp, true, nil
}

func (m *memLedger) PerformPayment(_ context.Context, id int64, at time.Time, _ string) (Payment, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	p := m.byID(id)
	if p == nil {
		return Payment{}, ErrNotFound
	}
	switch p.State {
	case PaymentPerformed:
		return *p, nil
	case PaymentCreated:
	default:
		return Payment{}, ErrStateConflict
	}
	inv := m.invoices[p.InvoiceID]
	if inv == nil || inv.Status != InvoiceOpen {
		return Payment{}, ErrInvoiceNotPayable
	}
	if inv.AmountUZS != p.AmountUZS {
		return Payment{}, ErrAmountMismatch
	}
	p.State, p.PerformedAt = PaymentPerformed, &at
	inv.Status, inv.PaidAt, inv.Provider, inv.ProviderTxnID = InvoicePaid, &at, p.Provider, p.ProviderTxnID
	m.paid = append(m.paid, inv.ID)
	return *p, nil
}

func (m *memLedger) CancelPayment(_ context.Context, id int64, at time.Time, reason int) (Payment, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	p := m.byID(id)
	if p == nil {
		return Payment{}, ErrNotFound
	}
	switch p.State {
	case PaymentCanceled, PaymentCanceledAfterPerform:
		return *p, nil
	case PaymentPerformed:
		return *p, ErrStateConflict
	}
	r := reason
	p.State, p.CanceledAt, p.CancelReason = PaymentCanceled, &at, &r
	return *p, nil
}

func (m *memLedger) PaymentsByProviderTime(_ context.Context, provider string, from, to int64) ([]Payment, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	var out []Payment
	for _, p := range m.payments {
		if p.Provider == provider && p.ProviderTime >= from && p.ProviderTime <= to {
			out = append(out, *p)
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ProviderTime < out[j].ProviderTime })
	return out, nil
}
