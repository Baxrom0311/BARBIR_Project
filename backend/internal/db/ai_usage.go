package db

import (
	"context"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"
)

// AIUsageStore keeps the per-shop monthly AI scan counter. Only PostgreSQL implements it (the JSON store answers
// 501 ai_requires_postgresql at the HTTP layer).
type AIUsageStore interface {
	// AIScansUsed returns the scans counted for the shop (from ctx) in the month of m.
	AIScansUsed(ctx context.Context, m time.Time) (int, error)
	// AIRecordScan atomically adds one scan and the token counts; it returns the new scan count.
	AIRecordScan(ctx context.Context, m time.Time, promptTokens, completionTokens int64) (int, error)
}

// AIMonth is the first day of the calendar month of t in shop time (Asia/Tashkent).
func AIMonth(t time.Time) time.Time {
	t = t.In(tashkentZone)
	return time.Date(t.Year(), t.Month(), 1, 0, 0, 0, 0, time.UTC)
}

func (s *Store) AIScansUsed(ctx context.Context, m time.Time) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	var n int
	err := s.pool.QueryRow(ctx, `SELECT scans FROM ai_usage WHERE shop_id = $1 AND month = $2::date`,
		ShopFrom(ctx), AIMonth(m).Format("2006-01-02")).Scan(&n)
	if errors.Is(err, pgx.ErrNoRows) {
		return 0, nil
	}
	return n, err
}

func (s *Store) AIRecordScan(ctx context.Context, m time.Time, promptTokens, completionTokens int64) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	var n int
	err := s.pool.QueryRow(ctx, `
		INSERT INTO ai_usage (shop_id, month, scans, prompt_tokens, completion_tokens)
		VALUES ($1, $2::date, 1, $3, $4)
		ON CONFLICT (shop_id, month) DO UPDATE SET
			scans = ai_usage.scans + 1,
			prompt_tokens = ai_usage.prompt_tokens + EXCLUDED.prompt_tokens,
			completion_tokens = ai_usage.completion_tokens + EXCLUDED.completion_tokens
		RETURNING scans`, ShopFrom(ctx), AIMonth(m).Format("2006-01-02"), promptTokens, completionTokens).Scan(&n)
	return n, err
}
