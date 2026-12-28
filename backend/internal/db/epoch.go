package db

import (
	"context"
	"errors"

	"github.com/jackc/pgx/v5"
)

// DataEpoch returns the server data epoch (table server_epoch, migration 030): a random id naming this copy of
// the data. The restore runbook rotates it after a restore from backup; a kassa that sees a new value re-sends
// its recent synced events (push is idempotent, so events the backup already holds change nothing). A missing
// row, which only a hand-edited database can have, is seeded here.
func (s *Store) DataEpoch(ctx context.Context) (string, error) {
	ctx = WithRLSBypass(ctx) // RLS: server-wide value
	var epoch string
	err := s.pool.QueryRow(ctx, `SELECT epoch FROM server_epoch WHERE id = 1`).Scan(&epoch)
	if errors.Is(err, pgx.ErrNoRows) {
		err = s.pool.QueryRow(ctx, `
			INSERT INTO server_epoch (id, epoch) VALUES (1, gen_random_uuid()::text)
			ON CONFLICT (id) DO UPDATE SET epoch = server_epoch.epoch
			RETURNING epoch`).Scan(&epoch)
	}
	if err != nil {
		return "", err
	}
	return epoch, nil
}
