package db

import (
	"context"
	"strconv"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	// DefaultQueryTimeout bounds one Store call to PostgreSQL (client side) when PoolOptions leaves it unset.
	DefaultQueryTimeout = 10 * time.Second
	// DefaultStatementTimeout is the server-side statement_timeout of every pooled connection.
	DefaultStatementTimeout = 30 * time.Second
	// idleInTxTimeout ends a session that sits idle inside an open transaction (a stuck handler must not hold
	// row locks or the per-shop advisory lock forever).
	idleInTxTimeout = 60 * time.Second
)

// PoolOptions tunes the PostgreSQL pool. Zero values take the defaults; a negative duration disables that bound.
type PoolOptions struct {
	// QueryTimeout is the client-side deadline of every Store statement (DB_QUERY_TIMEOUT). A caller deadline
	// that is earlier always wins.
	QueryTimeout time.Duration
	// StatementTimeout is the server-side statement_timeout (DB_STATEMENT_TIMEOUT), the backstop for queries the
	// client can no longer cancel.
	StatementTimeout time.Duration
	// MaxConns caps the pool (default 25).
	MaxConns int32
}

func (o PoolOptions) queryTimeout() time.Duration {
	switch {
	case o.QueryTimeout < 0:
		return 0
	case o.QueryTimeout == 0:
		return DefaultQueryTimeout
	}
	return o.QueryTimeout
}

func (o PoolOptions) statementTimeout() time.Duration {
	switch {
	case o.StatementTimeout < 0:
		return 0
	case o.StatementTimeout == 0:
		return DefaultStatementTimeout
	}
	return o.StatementTimeout
}

// applyPoolOptions sets the pool limits and the per-connection session timeouts on cfg.
func applyPoolOptions(cfg *pgxpool.Config, o PoolOptions) {
	cfg.MaxConns = 25
	if o.MaxConns > 0 {
		cfg.MaxConns = o.MaxConns
	}
	cfg.MinConns = 4
	if cfg.MinConns > cfg.MaxConns {
		cfg.MinConns = cfg.MaxConns
	}
	cfg.MaxConnLifetime = 30 * time.Minute
	cfg.MaxConnIdleTime = 5 * time.Minute
	cfg.HealthCheckPeriod = 30 * time.Second
	cfg.ConnConfig.ConnectTimeout = 5 * time.Second
	if cfg.ConnConfig.RuntimeParams == nil {
		cfg.ConnConfig.RuntimeParams = map[string]string{}
	}
	// Startup parameters: applied to every new session before the first query. An explicit value in
	// DATABASE_URL (e.g. ?statement_timeout=0) is kept.
	if _, set := cfg.ConnConfig.RuntimeParams["statement_timeout"]; !set {
		cfg.ConnConfig.RuntimeParams["statement_timeout"] = strconv.FormatInt(o.statementTimeout().Milliseconds(), 10)
	}
	if _, set := cfg.ConnConfig.RuntimeParams["idle_in_transaction_session_timeout"]; !set {
		cfg.ConnConfig.RuntimeParams["idle_in_transaction_session_timeout"] = strconv.FormatInt(idleInTxTimeout.Milliseconds(), 10)
	}
}

// timedPool is the Store's view of the pool: every call gets a deadline of at most timeout (the caller's own
// deadline wins when it is earlier), so no request path can hang on PostgreSQL. Rows / Row / BatchResults
// release their deadline when they are closed or scanned. Transactions get the same per-statement bound.
type timedPool struct {
	*pgxpool.Pool
	timeout time.Duration
}

func noCancel() {}

func boundCtx(ctx context.Context, d time.Duration) (context.Context, context.CancelFunc) {
	if d <= 0 {
		return ctx, noCancel
	}
	return context.WithTimeout(ctx, d)
}

func (p *timedPool) Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error) {
	ctx, cancel := boundCtx(ctx, p.timeout)
	defer cancel()
	return p.Pool.Exec(ctx, sql, args...)
}

func (p *timedPool) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	ctx, cancel := boundCtx(ctx, p.timeout)
	rows, err := p.Pool.Query(ctx, sql, args...)
	if err != nil {
		cancel()
		return nil, err
	}
	return &timedRows{Rows: rows, cancel: cancel}, nil
}

func (p *timedPool) QueryRow(ctx context.Context, sql string, args ...any) pgx.Row {
	ctx, cancel := boundCtx(ctx, p.timeout)
	return &timedRow{row: p.Pool.QueryRow(ctx, sql, args...), cancel: cancel}
}

func (p *timedPool) SendBatch(ctx context.Context, b *pgx.Batch) pgx.BatchResults {
	ctx, cancel := boundCtx(ctx, p.timeout)
	return &timedBatch{BatchResults: p.Pool.SendBatch(ctx, b), cancel: cancel}
}

func (p *timedPool) Begin(ctx context.Context) (pgx.Tx, error) {
	bctx, cancel := boundCtx(ctx, p.timeout)
	tx, err := p.Pool.Begin(bctx)
	cancel()
	if err != nil {
		return nil, err
	}
	return &timedTx{Tx: tx, timeout: p.timeout}, nil
}

// timedTx bounds every statement of a transaction (and its savepoints) like timedPool does.
type timedTx struct {
	pgx.Tx
	timeout time.Duration
}

func (t *timedTx) Begin(ctx context.Context) (pgx.Tx, error) {
	bctx, cancel := boundCtx(ctx, t.timeout)
	sp, err := t.Tx.Begin(bctx)
	cancel()
	if err != nil {
		return nil, err
	}
	return &timedTx{Tx: sp, timeout: t.timeout}, nil
}

func (t *timedTx) Commit(ctx context.Context) error {
	ctx, cancel := boundCtx(ctx, t.timeout)
	defer cancel()
	return t.Tx.Commit(ctx)
}

func (t *timedTx) Rollback(ctx context.Context) error {
	ctx, cancel := boundCtx(ctx, t.timeout)
	defer cancel()
	return t.Tx.Rollback(ctx)
}

func (t *timedTx) Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error) {
	ctx, cancel := boundCtx(ctx, t.timeout)
	defer cancel()
	return t.Tx.Exec(ctx, sql, args...)
}

func (t *timedTx) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	ctx, cancel := boundCtx(ctx, t.timeout)
	rows, err := t.Tx.Query(ctx, sql, args...)
	if err != nil {
		cancel()
		return nil, err
	}
	return &timedRows{Rows: rows, cancel: cancel}, nil
}

func (t *timedTx) QueryRow(ctx context.Context, sql string, args ...any) pgx.Row {
	ctx, cancel := boundCtx(ctx, t.timeout)
	return &timedRow{row: t.Tx.QueryRow(ctx, sql, args...), cancel: cancel}
}

func (t *timedTx) SendBatch(ctx context.Context, b *pgx.Batch) pgx.BatchResults {
	ctx, cancel := boundCtx(ctx, t.timeout)
	return &timedBatch{BatchResults: t.Tx.SendBatch(ctx, b), cancel: cancel}
}

func (t *timedTx) CopyFrom(ctx context.Context, table pgx.Identifier, columns []string, src pgx.CopyFromSource) (int64, error) {
	ctx, cancel := boundCtx(ctx, t.timeout)
	defer cancel()
	return t.Tx.CopyFrom(ctx, table, columns, src)
}

// timedRows releases the deadline once the result set is exhausted or closed.
type timedRows struct {
	pgx.Rows
	cancel context.CancelFunc
}

func (r *timedRows) Next() bool {
	if r.Rows.Next() {
		return true
	}
	r.cancel()
	return false
}

func (r *timedRows) Close() {
	r.Rows.Close()
	r.cancel()
}

// timedRow releases the deadline after Scan (QueryRow defers all work to Scan).
type timedRow struct {
	row    pgx.Row
	cancel context.CancelFunc
}

func (r *timedRow) Scan(dest ...any) error {
	defer r.cancel()
	return r.row.Scan(dest...)
}

// timedBatch releases the deadline when the batch results are closed.
type timedBatch struct {
	pgx.BatchResults
	cancel context.CancelFunc
}

func (b *timedBatch) Close() error {
	defer b.cancel()
	return b.BatchResults.Close()
}
