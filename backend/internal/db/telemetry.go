package db

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// CommandSendDiagnostics asks a kassa to upload its PII-free diagnostics bundle.
const CommandSendDiagnostics = "send_diagnostics"

// maxTakeCommands bounds the commands handed to a kassa in one heartbeat reply.
const maxTakeCommands = 5

// ErrUnknownDevice is returned when the device id is not registered for the shop.
var ErrUnknownDevice = errors.New("device_not_found")

// ErrCommandNotFound is returned when no open command with that id exists for the device.
var ErrCommandNotFound = errors.New("command_not_found")

// TelemetryStore serves the remote device commands (send_diagnostics) and the telemetry history cleanup. Only
// PostgreSQL implements it (the handlers answer 501 otherwise). Every method is scoped to the shop carried by ctx,
// except CleanupTelemetry, which covers every shop.
type TelemetryStore interface {
	// QueueDeviceCommand queues a command for a registered device (ErrUnknownDevice otherwise). An identical
	// command still open and younger than 15 minutes is returned instead (created = false).
	QueueDeviceCommand(ctx context.Context, deviceID, kind string) (cmd models.DeviceCommand, created bool, err error)
	// TakeDeviceCommands returns the device's open commands that are due for (re)delivery and marks them
	// delivered: never delivered yet, or delivered more than 15 minutes ago without an answer; at most 24 hours old.
	TakeDeviceCommands(ctx context.Context, deviceID string) ([]models.DeviceCommand, error)
	// CompleteDiagnostics stores an uploaded diagnostics bundle (a JSON object) as the result of the command and
	// of the device's older delivered send_diagnostics commands. ErrCommandNotFound when nothing matched.
	CompleteDiagnostics(ctx context.Context, deviceID, commandID string, result []byte) error
	// ListDeviceCommands returns the device's newest commands (with results) first.
	ListDeviceCommands(ctx context.Context, deviceID string, limit int) ([]models.DeviceCommand, error)
	// CleanupTelemetry drops telemetry history and commands older than 30 days; returns the history rows deleted.
	CleanupTelemetry(ctx context.Context) (int64, error)
}

func formatTS(t *time.Time) string {
	if t == nil {
		return ""
	}
	return t.UTC().Format(time.RFC3339)
}

const commandColumns = `id, device_id, kind, created_at, delivered_at, done_at, result`

func scanCommands(rows pgx.Rows) ([]models.DeviceCommand, error) {
	defer rows.Close()
	out := make([]models.DeviceCommand, 0, 4)
	for rows.Next() {
		var c models.DeviceCommand
		var created time.Time
		var delivered, done *time.Time
		var result []byte
		if err := rows.Scan(&c.ID, &c.DeviceID, &c.Kind, &created, &delivered, &done, &result); err != nil {
			return nil, err
		}
		c.CreatedAt = formatTS(&created)
		c.DeliveredAt = formatTS(delivered)
		c.DoneAt = formatTS(done)
		if len(result) > 0 {
			c.Result = json.RawMessage(result)
		}
		out = append(out, c)
	}
	return out, rows.Err()
}

// QueueDeviceCommand implements TelemetryStore.
func (s *Store) QueueDeviceCommand(ctx context.Context, deviceID, kind string) (models.DeviceCommand, bool, error) {
	if err := requireShop(ctx); err != nil {
		return models.DeviceCommand{}, false, err
	}
	shop := ShopFrom(ctx)
	var known bool
	if err := s.pool.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM devices WHERE shop_id = $1 AND device_id = $2)`,
		shop, deviceID).Scan(&known); err != nil {
		return models.DeviceCommand{}, false, err
	}
	if !known {
		return models.DeviceCommand{}, false, ErrUnknownDevice
	}
	rows, err := s.pool.Query(ctx, `
		SELECT `+commandColumns+` FROM device_commands
		WHERE shop_id = $1 AND device_id = $2 AND kind = $3 AND done_at IS NULL
		  AND created_at > NOW() - INTERVAL '15 minutes'
		ORDER BY created_at DESC LIMIT 1
	`, shop, deviceID, kind)
	if err != nil {
		return models.DeviceCommand{}, false, err
	}
	open, err := scanCommands(rows)
	if err != nil {
		return models.DeviceCommand{}, false, err
	}
	if len(open) > 0 {
		return open[0], false, nil
	}
	rows, err = s.pool.Query(ctx, `
		INSERT INTO device_commands (shop_id, device_id, kind) VALUES ($1, $2, $3)
		RETURNING `+commandColumns, shop, deviceID, kind)
	if err != nil {
		return models.DeviceCommand{}, false, err
	}
	made, err := scanCommands(rows)
	if err != nil {
		return models.DeviceCommand{}, false, err
	}
	if len(made) == 0 {
		return models.DeviceCommand{}, false, errors.New("insert device command returned no row")
	}
	return made[0], true, nil
}

// TakeDeviceCommands implements TelemetryStore.
func (s *Store) TakeDeviceCommands(ctx context.Context, deviceID string) ([]models.DeviceCommand, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		UPDATE device_commands SET delivered_at = NOW()
		WHERE id IN (
			SELECT id FROM device_commands
			WHERE shop_id = $1 AND device_id = $2 AND done_at IS NULL
			  AND created_at > NOW() - INTERVAL '24 hours'
			  AND (delivered_at IS NULL OR delivered_at < NOW() - INTERVAL '15 minutes')
			ORDER BY created_at LIMIT $3
			FOR UPDATE SKIP LOCKED
		)
		RETURNING `+commandColumns, ShopFrom(ctx), deviceID, maxTakeCommands)
	if err != nil {
		return nil, err
	}
	return scanCommands(rows)
}

// CompleteDiagnostics implements TelemetryStore.
func (s *Store) CompleteDiagnostics(ctx context.Context, deviceID, commandID string, result []byte) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	tag, err := s.pool.Exec(ctx, `
		UPDATE device_commands SET done_at = NOW(), delivered_at = COALESCE(delivered_at, NOW()), result = $5::jsonb
		WHERE shop_id = $1 AND device_id = $2 AND kind = $4 AND done_at IS NULL
		  AND (id = $3 OR (delivered_at IS NOT NULL AND created_at <= (
			SELECT c.created_at FROM device_commands c WHERE c.id = $3 AND c.shop_id = $1 AND c.device_id = $2)))
	`, ShopFrom(ctx), deviceID, commandID, CommandSendDiagnostics, string(result))
	if err != nil {
		return err
	}
	if tag.RowsAffected() == 0 {
		return ErrCommandNotFound
	}
	return nil
}

// ListDeviceCommands implements TelemetryStore.
func (s *Store) ListDeviceCommands(ctx context.Context, deviceID string, limit int) ([]models.DeviceCommand, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if limit < 1 || limit > 50 {
		limit = 10
	}
	rows, err := s.pool.Query(ctx, `
		SELECT `+commandColumns+` FROM device_commands
		WHERE shop_id = $1 AND device_id = $2
		ORDER BY created_at DESC LIMIT $3
	`, ShopFrom(ctx), deviceID, limit)
	if err != nil {
		return nil, err
	}
	return scanCommands(rows)
}

// CleanupTelemetry implements TelemetryStore (every shop).
func (s *Store) CleanupTelemetry(ctx context.Context) (int64, error) {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	var n int64
	err := s.pool.QueryRow(ctx, `SELECT cleanup_device_telemetry()`).Scan(&n)
	return n, err
}
