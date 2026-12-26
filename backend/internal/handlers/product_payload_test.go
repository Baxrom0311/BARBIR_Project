package handlers

import (
	"encoding/json"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestMarshalProductPayloadKeepsOnlySentOptionalFields(t *testing.T) {
	exp := "2027-01-25"
	days := 30
	p := models.Product{ID: "p", Name: "Sut", Barcode: "1", Unit: "litr", IsWeighed: true, ExpiryDate: &exp, ExpiryDays: &days}

	raw, err := marshalProductPayload(p, true, true, true, true)
	if err != nil {
		t.Fatal(err)
	}
	var m map[string]json.RawMessage
	if err := json.Unmarshal(raw, &m); err != nil {
		t.Fatal(err)
	}
	if string(m["unit"]) != `"litr"` || string(m["is_weighed"]) != "true" {
		t.Fatalf("unit/is_weighed must round-trip: %s", raw)
	}
	if _, ok := m["expiry_date"]; ok {
		t.Fatalf("read-only expiry fields must never reach an event: %s", raw)
	}

	// an old client that sent neither: both are left out so the stored values stay
	raw, err = marshalProductPayload(models.Product{ID: "p", Name: "Cola", Barcode: "2"}, false, false, false, false)
	if err != nil {
		t.Fatal(err)
	}
	m = map[string]json.RawMessage{}
	if err := json.Unmarshal(raw, &m); err != nil {
		t.Fatal(err)
	}
	for _, k := range []string{"unit", "is_weighed", "cost_price", "is_active"} {
		if _, ok := m[k]; ok {
			t.Fatalf("%s must be omitted: %s", k, raw)
		}
	}
}
