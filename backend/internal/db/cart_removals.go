package db

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// cartRemoval is the payload of a cart_removal event: one product (quantity) a cashier took off a receipt BEFORE
// payment. Field names match CartRemovalRow in desktop/src/db/cart_audit.rs.
type cartRemoval struct {
	ID          string `json:"id"`
	ShiftID     string `json:"shift_id"`
	StaffID     string `json:"staff_id"`
	CashierName string `json:"cashier_name"`
	ProductID   string `json:"product_id"`
	ProductName string `json:"product_name"`
	QtyBase     int64  `json:"qty_base"`
	Unit        string `json:"unit"`
	Amount      int64  `json:"amount"`
	Action      string `json:"action"`
	CreatedAt   string `json:"created_at"`
}

// parseCartRemoval decodes and validates a cart_removal payload. Malformed means: not decodable (including a
// non-integer qty_base / amount) or a quantity that is not positive. Missing id / unit / created_at are filled
// from the event; a negative amount is stored as 0 (the desktop never sends one).
func parseCartRemoval(ev models.OutboxEvent) (cartRemoval, error) {
	var cr cartRemoval
	if err := json.Unmarshal(ev.Payload, &cr); err != nil {
		return cr, fmt.Errorf("malformed payload: %v", err)
	}
	if cr.QtyBase <= 0 {
		return cr, errors.New("cart_removal with non-positive qty_base")
	}
	if strings.TrimSpace(cr.ID) == "" {
		cr.ID = ev.ID
	}
	if strings.TrimSpace(cr.Unit) == "" {
		cr.Unit = "dona"
	}
	if strings.TrimSpace(cr.CreatedAt) == "" {
		cr.CreatedAt = ev.CreatedAt
	}
	if cr.Amount < 0 {
		cr.Amount = 0
	}
	return cr, nil
}
