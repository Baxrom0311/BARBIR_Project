package models

import "testing"

func TestParseCafeAlertConfig(t *testing.T) {
	if got := ParseCafeAlertConfig(nil); got != DefaultCafeAlertSettings() {
		t.Fatalf("nil = %+v", got)
	}
	if got := ParseCafeAlertConfig([]byte("not json")); got != DefaultCafeAlertSettings() {
		t.Fatalf("bad json = %+v", got)
	}
	got := ParseCafeAlertConfig([]byte(`{"refund_min_uzs":0,"call_ack_min":99,"late_factor":-3,"cod_min":30}`))
	if got.RefundMinUZS != 0 || got.CallAckMin != AlertMaxCallMin || got.LateFactor != 0 || got.CODMinutes != 30 ||
		got.DiscountMinUZS != DefaultAlertDiscountMinUZS || got.ShiftRefunds != DefaultAlertShiftRefunds {
		t.Fatalf("partial = %+v", got)
	}
	// round trip; Enabled / EnabledAt are not part of the JSON
	s := DefaultCafeAlertSettings()
	s.Enabled, s.ShiftRefundPct = true, 35
	back := ParseCafeAlertConfig(s.ConfigJSON())
	if back.Enabled || back.ShiftRefundPct != 35 {
		t.Fatalf("round trip = %+v", back)
	}
}

func TestAlertRefundCancelled(t *testing.T) {
	if !(AlertRefund{HasOrder: true, OrderUZS: 100, RefundedUZS: 100}).Cancelled() {
		t.Fatal("full refund not cancelled")
	}
	if (AlertRefund{HasOrder: true, OrderUZS: 100, RefundedUZS: 40}).Cancelled() || (AlertRefund{RefundedUZS: 1}).Cancelled() {
		t.Fatal("partial / unlinked counted as cancelled")
	}
}
