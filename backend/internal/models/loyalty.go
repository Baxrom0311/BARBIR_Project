package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

// Loyalty (cashback by phone number, cafe phase 4). The kassas keep an append-only ledger per phone and push every
// entry as a loyalty_entry sync event (idempotent by id). The balance of a phone is the sum of its entries.
const (
	LoyaltyKindEarn   = "earn"
	LoyaltyKindSpend  = "spend"
	LoyaltyKindRefund = "refund_reversal"

	// MaxLoyaltyIDChars bounds the entry id and sale_id (UUID v7 from the kassa = 36).
	MaxLoyaltyIDChars = 64
	// LoyaltyEntriesLimit is how many recent entries GET /api/v1/loyalty/{phone} returns.
	LoyaltyEntriesLimit = 20
)

// LoyaltyEntry is one ledger line, also the loyalty_entry payload (desktop cafe/loyalty.rs LoyaltyEntry).
type LoyaltyEntry struct {
	ID        string `json:"id"`
	Phone     string `json:"phone"`
	Delta     int64  `json:"delta"`
	SaleID    string `json:"sale_id"`
	Kind      string `json:"kind"`
	CreatedAt string `json:"created_at"`
}

// LoyaltyBalance is the reply of GET /api/v1/loyalty/{phone}: balance + newest entries first.
type LoyaltyBalance struct {
	Phone   string         `json:"phone"`
	Balance int64          `json:"balance"`
	Entries []LoyaltyEntry `json:"entries"`
}

// NormalizeUzPhone turns any spelling of an Uzbek mobile number (901234567, +998901234567, "+998 90 123-45-67")
// into the ledger key the kassas use: "+998 90 123 45 67". Only digits, spaces, +, -, ( and ) are allowed.
func NormalizeUzPhone(raw string) (string, error) {
	raw = strings.TrimSpace(raw)
	var digits strings.Builder
	for _, r := range raw {
		switch {
		case r >= '0' && r <= '9':
			digits.WriteRune(r)
		case r == ' ' || r == '+' || r == '-' || r == '(' || r == ')':
		default:
			return "", errors.New("phone has invalid characters")
		}
	}
	d := digits.String()
	switch {
	case len(d) == 12 && strings.HasPrefix(d, "998"):
		d = d[3:]
	case len(d) == 9 && !strings.HasPrefix(raw, "+"):
	default:
		return "", errors.New("phone must be 9 digits (90 123 45 67) or +998 and 9 digits")
	}
	if d[2:] == "0000000" {
		return "", errors.New("phone is not a real number")
	}
	return fmt.Sprintf("+998 %s %s %s %s", d[0:2], d[2:5], d[5:7], d[7:9]), nil
}

// ParseLoyaltyEntry validates a loyalty_entry payload: an id, a valid phone (returned normalized), a known kind
// whose sign matches delta (earn > 0, spend < 0, refund_reversal != 0) and an optional sale_id.
func ParseLoyaltyEntry(raw []byte) (LoyaltyEntry, error) {
	var e LoyaltyEntry
	if err := json.Unmarshal(raw, &e); err != nil {
		return LoyaltyEntry{}, fmt.Errorf("loyalty_entry: %w", err)
	}
	e.ID = strings.TrimSpace(e.ID)
	e.SaleID = strings.TrimSpace(e.SaleID)
	e.Kind = strings.TrimSpace(e.Kind)
	e.CreatedAt = strings.TrimSpace(e.CreatedAt)
	if e.ID == "" || len(e.ID) > MaxLoyaltyIDChars {
		return LoyaltyEntry{}, errors.New("loyalty_entry id must be 1..64 characters")
	}
	if len(e.SaleID) > MaxLoyaltyIDChars {
		return LoyaltyEntry{}, errors.New("loyalty_entry sale_id too long")
	}
	ok := false
	switch e.Kind {
	case LoyaltyKindEarn:
		ok = e.Delta > 0
	case LoyaltyKindSpend:
		ok = e.Delta < 0
	case LoyaltyKindRefund:
		ok = e.Delta != 0
	}
	if !ok {
		return LoyaltyEntry{}, fmt.Errorf("loyalty_entry kind %q with delta %d is not valid", e.Kind, e.Delta)
	}
	phone, err := NormalizeUzPhone(e.Phone)
	if err != nil {
		return LoyaltyEntry{}, fmt.Errorf("loyalty_entry: %w", err)
	}
	e.Phone = phone
	return e, nil
}
