package billing

import (
	"context"
	"time"
)

// Ledger is what the provider webhooks (Payme, Click) need. Every method is safe under concurrent and repeated
// provider calls: CreatePayment is idempotent by (provider, provider_txn_id), PerformPayment and CancelPayment
// only move a payment out of 'created' once (a repeat returns the stored payment). The PostgreSQL Store
// implements it (wrapped by Service, which adds the license sync); tests use an in-memory fake.
type Ledger interface {
	// InvoiceByID returns ErrNotFound for an unknown (or malformed) id.
	InvoiceByID(ctx context.Context, id string) (Invoice, error)
	// PaymentByTxn returns ErrNotFound when the provider transaction is unknown.
	PaymentByTxn(ctx context.Context, provider, txnID string) (Payment, error)
	// PendingPayment returns a payment of the provider still in 'created' on the invoice (found=false if none).
	PendingPayment(ctx context.Context, provider, invoiceID string) (Payment, bool, error)
	// CreatePayment inserts p in state 'created'; if (provider, provider_txn_id) exists it returns the stored
	// row and created=false.
	CreatePayment(ctx context.Context, p Payment, raw []byte) (Payment, bool, error)
	// PerformPayment marks a created payment performed, the invoice paid and extends the subscription, in one
	// transaction. A payment that is already performed is returned unchanged. ErrStateConflict: canceled;
	// ErrInvoiceNotPayable: the invoice is not open (paid by another payment, void); ErrAmountMismatch.
	PerformPayment(ctx context.Context, paymentID int64, at time.Time, actor string) (Payment, error)
	// CancelPayment cancels a created payment (reason is the provider's code). An already canceled payment is
	// returned unchanged; a performed one is ErrStateConflict.
	CancelPayment(ctx context.Context, paymentID int64, at time.Time, reason int) (Payment, error)
	// PaymentsByProviderTime lists the provider's payments with from <= provider_time <= to (ms), oldest first.
	PaymentsByProviderTime(ctx context.Context, provider string, from, to int64) ([]Payment, error)
}
