package db

import (
	"context"
	"errors"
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
	// RLSContext makes every shop-scoped Store call run in a short transaction that first sets app.shop_id
	// (or app.rls_bypass) with set_config(..., true), so the RLS policies of migration 040 see the caller's
	// shop (DB_RLS_CONTEXT=true; always on with RLSForce). Off: statements run exactly as before.
	RLSContext bool
	// SetRLSForce makes Connect manage the FORCE flag of every shop table (the server: always): FORCE ROW
	// LEVEL SECURITY when RLSForce (DB_RLS_FORCE=true), NO FORCE otherwise, so the owning role keeps
	// bypassing the policies (the default: production unchanged). Without it the flags stay as found.
	SetRLSForce bool
	RLSForce    bool
	// SkipMigrations connects without applying migrations, the tenant backfill or the RLS mode: for a role
	// that owns nothing (the CI RLS job's non-owner role; a future baribiz_app DSN).
	SkipMigrations bool
	// PlatformURL is an optional separate DSN for the platform pool (Store.Pool: backups, alerts engine,
	// metrics, tenant purge), e.g. a BYPASSRLS role (DB_PLATFORM_URL). Empty: the main DSN.
	PlatformURL string
}

func (o PoolOptions) rlsContext() bool { return o.RLSContext || o.RLSForce }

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
//
// With rls set, every call whose context carries a shop (WithShop) or the platform bypass (WithRLSBypass) runs
// inside its own short transaction that starts with set_config('app.shop_id' | 'app.rls_bypass', ..., true).
// The setting is transaction-local: it ends with COMMIT / ROLLBACK, so it can never leak to the next user of
// the pooled connection. Unscoped calls run as plain statements (and see no shop rows once RLS is enforced).
type timedPool struct {
	*pgxpool.Pool
	timeout time.Duration
	rls     bool
}

// scope returns the RLS setting a call with ctx needs (ok=false: run the statement as is).
func (p *timedPool) scope(ctx context.Context) (name, value string, ok bool) {
	if !p.rls {
		return "", "", false
	}
	return rlsSetting(ctx)
}

// beginScoped opens the per-call transaction and applies the RLS setting.
func (p *timedPool) beginScoped(ctx context.Context, name, value string) (pgx.Tx, error) {
	tx, err := p.Pool.Begin(ctx)
	if err != nil {
		return nil, err
	}
	if _, err := tx.Exec(ctx, setLocalSQL, name, value); err != nil {
		_ = tx.Rollback(ctx)
		return nil, err
	}
	return tx, nil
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
	name, value, scoped := p.scope(ctx)
	if !scoped {
		return p.Pool.Exec(ctx, sql, args...)
	}
	tx, err := p.beginScoped(ctx, name, value)
	if err != nil {
		return pgconn.CommandTag{}, err
	}
	tag, err := tx.Exec(ctx, sql, args...)
	if err != nil {
		_ = tx.Rollback(ctx)
		return tag, err
	}
	return tag, tx.Commit(ctx)
}

func (p *timedPool) Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error) {
	ctx, cancel := boundCtx(ctx, p.timeout)
	name, value, scoped := p.scope(ctx)
	if !scoped {
		rows, err := p.Pool.Query(ctx, sql, args...)
		if err != nil {
			cancel()
			return nil, err
		}
		return &timedRows{Rows: rows, cancel: cancel}, nil
	}
	tx, err := p.beginScoped(ctx, name, value)
	if err != nil {
		cancel()
		return nil, err
	}
	rows, err := tx.Query(ctx, sql, args...)
	if err != nil {
		_ = tx.Rollback(ctx)
		cancel()
		return nil, err
	}
	return &txRows{Rows: rows, tx: tx, ctx: ctx, cancel: cancel}, nil
}

func (p *timedPool) QueryRow(ctx context.Context, sql string, args ...any) pgx.Row {
	ctx, cancel := boundCtx(ctx, p.timeout)
	name, value, scoped := p.scope(ctx)
	if !scoped {
		return &timedRow{row: p.Pool.QueryRow(ctx, sql, args...), cancel: cancel}
	}
	tx, err := p.beginScoped(ctx, name, value)
	if err != nil {
		cancel()
		return errRow{err: err}
	}
	return &txRow{row: tx.QueryRow(ctx, sql, args...), tx: tx, ctx: ctx, cancel: cancel}
}

func (p *timedPool) SendBatch(ctx context.Context, b *pgx.Batch) pgx.BatchResults {
	ctx, cancel := boundCtx(ctx, p.timeout)
	name, value, scoped := p.scope(ctx)
	if !scoped {
		return &timedBatch{BatchResults: p.Pool.SendBatch(ctx, b), cancel: cancel}
	}
	tx, err := p.beginScoped(ctx, name, value)
	if err != nil {
		cancel()
		return errBatch{err: err}
	}
	return &txBatch{BatchResults: tx.SendBatch(ctx, b), tx: tx, ctx: ctx, cancel: cancel}
}

func (p *timedPool) Begin(ctx context.Context) (pgx.Tx, error) {
	return p.BeginTx(ctx, pgx.TxOptions{})
}

// BeginTx is Begin with transaction options (e.g. a REPEATABLE READ, READ ONLY snapshot read). The shop scope is
// still set first; under REPEATABLE READ every later statement then sees that same snapshot.
func (p *timedPool) BeginTx(ctx context.Context, opts pgx.TxOptions) (pgx.Tx, error) {
	bctx, cancel := boundCtx(ctx, p.timeout)
	tx, err := p.Pool.BeginTx(bctx, opts)
	cancel()
	if err != nil {
		return nil, err
	}
	if name, value, scoped := p.scope(ctx); scoped {
		sctx, scancel := boundCtx(ctx, p.timeout)
		_, err := tx.Exec(sctx, setLocalSQL, name, value)
		scancel()
		if err != nil {
			rctx, rcancel := boundCtx(context.WithoutCancel(ctx), p.timeout)
			_ = tx.Rollback(rctx)
			rcancel()
			return nil, err
		}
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

// txRows are the rows of a scoped Query: the per-call transaction ends (COMMIT, or ROLLBACK after an error)
// once the result set is exhausted or closed.
type txRows struct {
	pgx.Rows
	tx     pgx.Tx
	ctx    context.Context
	cancel context.CancelFunc
	done   bool
	err    error
}

func (r *txRows) Next() bool {
	if r.Rows.Next() {
		return true
	}
	r.finish()
	return false
}

func (r *txRows) Close() { r.finish() }

func (r *txRows) Err() error {
	if err := r.Rows.Err(); err != nil {
		return err
	}
	return r.err
}

func (r *txRows) finish() {
	if r.done {
		return
	}
	r.done = true
	r.Rows.Close()
	if r.Rows.Err() != nil {
		_ = r.tx.Rollback(r.ctx)
	} else if err := r.tx.Commit(r.ctx); err != nil {
		r.err = err
	}
	r.cancel()
}

// txRow is the row of a scoped QueryRow: Scan, then COMMIT (a write with RETURNING is only done once the
// commit succeeded, so its error is returned).
type txRow struct {
	row    pgx.Row
	tx     pgx.Tx
	ctx    context.Context
	cancel context.CancelFunc
}

func (r *txRow) Scan(dest ...any) error {
	defer r.cancel()
	err := r.row.Scan(dest...)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		_ = r.tx.Rollback(r.ctx)
		return err
	}
	if cerr := r.tx.Commit(r.ctx); cerr != nil {
		return cerr
	}
	return err
}

// errRow is a QueryRow that failed before the statement ran.
type errRow struct{ err error }

func (r errRow) Scan(...any) error { return r.err }

// txBatch is a scoped SendBatch: Close ends the per-call transaction.
type txBatch struct {
	pgx.BatchResults
	tx     pgx.Tx
	ctx    context.Context
	cancel context.CancelFunc
	done   bool
}

func (b *txBatch) Close() error {
	if b.done {
		return nil
	}
	b.done = true
	defer b.cancel()
	if err := b.BatchResults.Close(); err != nil {
		_ = b.tx.Rollback(b.ctx)
		return err
	}
	return b.tx.Commit(b.ctx)
}

// errBatch is a SendBatch that failed before any statement ran.
type errBatch struct{ err error }

func (b errBatch) Exec() (pgconn.CommandTag, error) { return pgconn.CommandTag{}, b.err }
func (b errBatch) Query() (pgx.Rows, error)         { return nil, b.err }
func (b errBatch) QueryRow() pgx.Row                { return errRow{err: b.err} }
func (b errBatch) Close() error                     { return b.err }
