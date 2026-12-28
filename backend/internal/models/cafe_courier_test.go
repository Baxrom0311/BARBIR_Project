package models

import "testing"

func TestSummarizeCouriers(t *testing.T) {
	rep := SummarizeCouriers([]CourierOrder{
		{Courier: "Vali", Status: DeliveryDelivered, Payment: DeliveryCOD, FeeUZS: 10000, TotalUZS: 60000},
		{Courier: "Ali", Status: DeliveryOnWay, Payment: DeliveryCOD, FeeUZS: 5000, TotalUZS: 40000},
		{Courier: "Ali", Status: DeliveryDelivered, Payment: DeliveryPaid, FeeUZS: 5000, TotalUZS: 30000},
		{Courier: "", Status: "", Payment: DeliveryCOD, FeeUZS: 0, TotalUZS: 20000},                  // no event yet = cooking
		{Courier: "Ali", Status: DeliveryCancelled, Payment: DeliveryCOD, FeeUZS: 9000, TotalUZS: 9}, // left out
	})
	want := []CourierDay{
		{Courier: "", Open: 1, CODOutstandingUZS: 20000},
		{Courier: "Ali", Delivered: 1, Open: 1, FeesUZS: 10000, CODOutstandingUZS: 40000},
		{Courier: "Vali", Delivered: 1, FeesUZS: 10000, CODCollectedUZS: 60000},
	}
	if len(rep.Couriers) != len(want) {
		t.Fatalf("couriers = %+v", rep.Couriers)
	}
	for i := range want {
		if rep.Couriers[i] != want[i] {
			t.Errorf("%d: %+v want %+v", i, rep.Couriers[i], want[i])
		}
	}
	if rep.Delivered != 2 || rep.Open != 2 || rep.FeesUZS != 20000 || rep.CODCollectedUZS != 60000 || rep.CODOutstandingUZS != 60000 {
		t.Fatalf("totals = %+v", rep)
	}
	if empty := SummarizeCouriers(nil); len(empty.Couriers) != 0 || empty.Open != 0 {
		t.Fatalf("empty = %+v", empty)
	}
}
