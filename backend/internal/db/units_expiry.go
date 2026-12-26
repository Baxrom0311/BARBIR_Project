package db

import (
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// expiryLayout is the wire format of a delivery's expiry date.
const expiryLayout = "2006-01-02"

// expiryDaysLeft returns the whole days from today (Tashkent) to the expiry date; negative = already expired.
// ok is false when the date is empty or not YYYY-MM-DD.
func expiryDaysLeft(date string, now time.Time) (days int, ok bool) {
	date = strings.TrimSpace(date)
	if date == "" {
		return 0, false
	}
	exp, err := time.Parse(expiryLayout, date)
	if err != nil {
		return 0, false
	}
	n := now.In(tashkentZone)
	today := time.Date(n.Year(), n.Month(), n.Day(), 0, 0, 0, 0, time.UTC)
	return int(exp.Sub(today).Hours() / 24), true
}

// setProductExpiry fills ExpiryDate / ExpiryDays of a product from its latest dated delivery (empty = none).
func setProductExpiry(p *models.Product, date string, now time.Time) {
	date = strings.TrimSpace(date)
	days, ok := expiryDaysLeft(date, now)
	if !ok {
		p.ExpiryDate, p.ExpiryDays = nil, nil
		return
	}
	p.ExpiryDate = &date
	p.ExpiryDays = &days
}
