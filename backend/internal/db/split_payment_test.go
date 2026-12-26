package db

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestSaleSplitDerivation(t *testing.T) {
	cases := []struct {
		name    string
		s       models.SaleRecord
		c, k, d int64
	}{
		{"old cash", models.SaleRecord{PaymentMethod: "cash", TotalUZS: 100}, 100, 0, 0},
		{"old card", models.SaleRecord{PaymentMethod: "card", TotalUZS: 100}, 0, 100, 0},
		{"old debt", models.SaleRecord{PaymentMethod: "debt", TotalUZS: 100}, 0, 0, 100},
		{"old refund keeps sign", models.SaleRecord{PaymentMethod: "cash", TotalUZS: -50, IsRefund: true}, -50, 0, 0},
		{"split", models.SaleRecord{PaymentMethod: "cash", TotalUZS: 230, CashUZS: 200, CardUZS: 30}, 200, 30, 0},
		{"split refund", models.SaleRecord{PaymentMethod: "card", TotalUZS: -230, CardUZS: -230, IsRefund: true}, 0, -230, 0},
		{"unknown method", models.SaleRecord{PaymentMethod: "mixed", TotalUZS: 10}, 0, 0, 0},
	}
	for _, c := range cases {
		cash, card, debt := c.s.Split()
		if cash != c.c || card != c.k || debt != c.d {
			t.Errorf("%s: got %d/%d/%d want %d/%d/%d", c.name, cash, card, debt, c.c, c.k, c.d)
		}
	}
}

func TestLocalStoreSplitSummary(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	now := nowISO()
	_, err = st.ProcessSyncBatch(context.Background(), "d", []models.OutboxEvent{
		ev("a", "sale", `{"id":"s1","total_uzs":230,"payment_method":"cash","cash_uzs":200,"card_uzs":30,"created_at":"`+now+`"}`),
		ev("b", "sale", `{"id":"s2","total_uzs":100,"payment_method":"debt","created_at":"`+now+`"}`),
		ev("c", "sale", `{"id":"s3","total_uzs":100,"payment_method":"debt","cash_uzs":40,"debt_uzs":60,"created_at":"`+now+`"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	sum, err := st.GetTodaySummary(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if sum.CashUZS != 240 || sum.CardUZS != 30 || sum.DebtUZS != 160 {
		t.Fatalf("summary %+v", sum)
	}
	debt, err := st.GetDebtSummary(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if debt.CustomerDebtUZS != 160 {
		t.Fatalf("customer debt %d, want 160 (only the nasiya parts)", debt.CustomerDebtUZS)
	}
}

func TestPostgresSplitPayment(t *testing.T) {
	st, ctx := pgTestStore(t)
	_ = filepath.Join
	now := nowISO()
	eff, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		// split: 200 cash + 30 card
		ev("s1", "sale", `{"id":"s1","total_uzs":230,"payment_method":"cash","cash_uzs":200,"card_uzs":30,"created_at":"`+now+`"}`),
		// old kassa: no split fields
		ev("s2", "sale", `{"id":"s2","total_uzs":100,"payment_method":"debt","created_at":"`+now+`"}`),
		// cash + nasiya
		ev("s3", "sale", `{"id":"s3","total_uzs":100,"payment_method":"debt","cash_uzs":40,"debt_uzs":60,"created_at":"`+now+`"}`),
		// refund chosen by the cashier: everything back by card
		ev("r1", "sale", `{"id":"r1","total_uzs":-230,"payment_method":"card","card_uzs":-230,"is_refund":true,"created_at":"`+now+`"}`),
		// GetDebtSummary reads the customer ledger balance: the kassa emits one nasiya line per debt part (100 + 60)
		ev("l2", "customer_debt_tx", `{"id":"cd2","customer_name":"Ali","tx_type":"debt","amount_uzs":100,"created_at":"`+now+`"}`),
		ev("l3", "customer_debt_tx", `{"id":"cd3","customer_name":"Ali","tx_type":"debt","amount_uzs":60,"created_at":"`+now+`"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.RejectedIDs) != 0 {
		t.Fatalf("rejected %v", eff.RejectedIDs)
	}
	sum, err := st.GetTodaySummary(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if sum.CashUZS != 240 || sum.CardUZS != 30-230 || sum.DebtUZS != 160 {
		t.Fatalf("summary %+v", sum)
	}
	debt, err := st.GetDebtSummary(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if debt.CustomerDebtUZS != 160 {
		t.Fatalf("customer debt %d", debt.CustomerDebtUZS)
	}
	var c, k, d int64
	if err := st.pool.QueryRow(ctx, `SELECT cash_uzs, card_uzs, debt_uzs FROM sales WHERE id='s2'`).Scan(&c, &k, &d); err != nil {
		t.Fatal(err)
	}
	if c != 0 || k != 0 || d != 100 {
		t.Fatalf("old payload not derived: %d/%d/%d", c, k, d)
	}
}
