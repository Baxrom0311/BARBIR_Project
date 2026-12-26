package db

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// MaxDevicesPerShop caps distinct device ids per shop so one token cannot mint unlimited ids.
const MaxDevicesPerShop = 20

// DeviceStaleAfter is how long a device may stay silent before its slot can be reclaimed once the cap is hit.
const DeviceStaleAfter = 90 * 24 * time.Hour

// DeviceTouchEvery throttles last_seen writes: a known device is written at most once per interval.
const DeviceTouchEvery = 60 * time.Second

// ErrTooManyDevices is returned by TouchDevice when a new device would exceed MaxDevicesPerShop.
var ErrTooManyDevices = errors.New("too_many_devices")

// ErrBusy is returned when a per-shop lock could not be taken within lockWait (the HTTP layer answers 503 "busy").
var ErrBusy = errors.New("busy")

// lockWait bounds how long a write waits for its shop lock. A variable so tests can shorten it.
var lockWait = 5 * time.Second

const (
	defaultPullLimit = 200
	maxPullLimit     = 500
	// maxPullBytes caps the serialized size of one pull page (about; one oversized event is still returned alone).
	maxPullBytes = 4 << 20
)

func clampPullLimit(n int) int {
	if n < 1 {
		return defaultPullLimit
	}
	if n > maxPullLimit {
		return maxPullLimit
	}
	return n
}

// pullEventSize approximates the JSON size of one pull event.
func pullEventSize(e models.PullEvent) int {
	return len(e.Payload) + len(e.EventID) + len(e.DeviceID) + len(e.EventType) + len(e.EntityID) + len(e.CreatedAt) + 128
}

// setLockTimeout bounds every lock wait of the transaction (advisory lock included); SQLSTATE 55P03 follows.
func setLockTimeout(ctx context.Context, tx pgx.Tx) error {
	_, err := tx.Exec(ctx, `SELECT set_config('lock_timeout', $1, true)`, fmt.Sprintf("%dms", lockWait.Milliseconds()))
	return err
}

// mapBusy turns a lock_not_available error (lock_timeout expired) into ErrBusy.
func mapBusy(err error) error {
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "55P03" {
		return ErrBusy
	}
	return err
}

// parseStockAdjust decodes and validates a stock_adjust payload. Malformed means: not decodable (including a
// non-integer delta_base), no product (neither id nor barcode) or a zero delta.
func parseStockAdjust(ev models.OutboxEvent) (models.StockAdjustRecord, error) {
	var adj models.StockAdjustRecord
	if err := json.Unmarshal(ev.Payload, &adj); err != nil {
		return adj, fmt.Errorf("malformed payload: %v", err)
	}
	adj.ProductID = strings.TrimSpace(adj.ProductID)
	adj.Barcode = strings.TrimSpace(adj.Barcode)
	if adj.ProductID == "" && adj.Barcode == "" {
		return adj, errors.New("stock_adjust without product")
	}
	if adj.DeltaBase == 0 {
		return adj, errors.New("stock_adjust with zero delta")
	}
	if strings.TrimSpace(adj.ID) == "" {
		adj.ID = ev.ID
	}
	return adj, nil
}
