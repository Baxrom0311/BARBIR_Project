package tenantbackup

import (
	"compress/gzip"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"io"
	"log"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"

	"filippo.io/age"
	"github.com/jackc/pgx/v5/pgxpool"
)

// DefaultKeep is how many daily files are kept per shop.
const DefaultKeep = 14

// Config configures the daily backup job.
type Config struct {
	Dir string // $TENANT_BACKUP_DIR; empty disables the job
	// Hour / Minute is the daily start time in Location (default 03:40 server local time).
	Hour, Minute int
	Location     *time.Location
	Keep         int    // files kept per shop (default 14)
	AgeRecipient string // optional age recipient (age1...); files then get the .age suffix
}

// ParseClock parses "HH:MM".
func ParseClock(s string) (h, m int, err error) {
	if _, err := fmt.Sscanf(strings.TrimSpace(s), "%d:%d", &h, &m); err != nil || h < 0 || h > 23 || m < 0 || m > 59 {
		return 0, 0, fmt.Errorf("invalid time %q, want HH:MM", s)
	}
	return h, m, nil
}

// NextRun returns the first instant strictly after now at hh:mm in loc.
func NextRun(now time.Time, hh, mm int, loc *time.Location) time.Time {
	n := now.In(loc)
	t := time.Date(n.Year(), n.Month(), n.Day(), hh, mm, 0, 0, loc)
	if !t.After(n) {
		t = time.Date(n.Year(), n.Month(), n.Day()+1, hh, mm, 0, 0, loc)
	}
	return t
}

var safeName = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`)

// ShopDirName maps a shop id to a safe directory name (unusual ids are hashed).
func ShopDirName(shop string) string {
	if safeName.MatchString(shop) && !strings.Contains(shop, "..") {
		return shop
	}
	sum := sha256.Sum256([]byte(shop))
	return "x-" + hex.EncodeToString(sum[:8])
}

var backupFile = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}\.ndjson\.gz(\.age)?$`)

// WriteShop writes today's export of one shop and applies the retention. It returns the final path.
func WriteShop(ctx context.Context, pool *pgxpool.Pool, cfg Config, shop string, now time.Time) (string, Stats, error) {
	dir := filepath.Join(cfg.Dir, ShopDirName(shop))
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", Stats{}, err
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		return "", Stats{}, err
	}
	name := now.In(cfg.Location).Format("2006-01-02") + ".ndjson.gz"
	var recipient age.Recipient
	if cfg.AgeRecipient != "" {
		r, err := age.ParseX25519Recipient(strings.TrimSpace(cfg.AgeRecipient))
		if err != nil {
			return "", Stats{}, fmt.Errorf("TENANT_BACKUP_AGE_RECIPIENT: %w", err)
		}
		recipient = r
		name += ".age"
	}
	final := filepath.Join(dir, name)

	tmp, err := os.CreateTemp(dir, ".tmp-*") // CreateTemp creates the file with mode 0600
	if err != nil {
		return "", Stats{}, err
	}
	tmpName := tmp.Name()
	cleanup := func() { _ = tmp.Close(); _ = os.Remove(tmpName) }

	var sink io.Writer = tmp
	var encCloser io.Closer
	if recipient != nil {
		w, err := age.Encrypt(tmp, recipient)
		if err != nil {
			cleanup()
			return "", Stats{}, err
		}
		sink, encCloser = w, w
	}
	gz := gzip.NewWriter(sink)
	st, err := Export(ctx, pool, shop, gz)
	if err != nil {
		cleanup()
		return "", st, err
	}
	if err := gz.Close(); err != nil {
		cleanup()
		return "", st, err
	}
	if encCloser != nil {
		if err := encCloser.Close(); err != nil {
			cleanup()
			return "", st, err
		}
	}
	if err := tmp.Sync(); err != nil {
		cleanup()
		return "", st, err
	}
	if fi, err := tmp.Stat(); err == nil {
		st.Bytes = fi.Size() // bytes on disk (compressed / encrypted)
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(tmpName)
		return "", st, err
	}
	if err := os.Chmod(tmpName, 0o600); err != nil {
		_ = os.Remove(tmpName)
		return "", st, err
	}
	if err := os.Rename(tmpName, final); err != nil {
		_ = os.Remove(tmpName)
		return "", st, err
	}
	if err := Prune(dir, cfg.keep()); err != nil {
		log.Printf("[tenant-backup] retention in %s failed: %v", filepath.Base(dir), err)
	}
	return final, st, nil
}

func (c Config) keep() int {
	if c.Keep < 1 {
		return DefaultKeep
	}
	return c.Keep
}

// Prune keeps the newest keep backup files of dir (names sort by date) and removes the rest, plus stale
// temp files of crashed runs older than a day.
func Prune(dir string, keep int) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	var files []string
	for _, e := range entries {
		switch {
		case e.IsDir():
		case backupFile.MatchString(e.Name()):
			files = append(files, e.Name())
		case strings.HasPrefix(e.Name(), ".tmp-"):
			if fi, err := e.Info(); err == nil && time.Since(fi.ModTime()) > 24*time.Hour {
				_ = os.Remove(filepath.Join(dir, e.Name()))
			}
		}
	}
	sort.Sort(sort.Reverse(sort.StringSlice(files)))
	for i := keep; i < len(files); i++ {
		if err := os.Remove(filepath.Join(dir, files[i])); err != nil {
			return err
		}
	}
	return nil
}

// BackupAll backs up every shop; one failing shop never stops the others. It logs one summary line per shop
// (row counts and bytes only, never row contents) and returns the number of failures.
func BackupAll(ctx context.Context, pool *pgxpool.Pool, cfg Config, now time.Time) int {
	shops, err := ListShops(ctx, pool)
	if err != nil {
		log.Printf("[tenant-backup] listing shops failed: %v", err)
		return 1
	}
	failed := 0
	for _, shop := range shops {
		if ctx.Err() != nil {
			return failed + 1
		}
		_, st, err := WriteShop(ctx, pool, cfg, shop, now)
		if err != nil {
			failed++
			log.Printf("[tenant-backup] shop=%s FAILED: %v", ShopDirName(shop), err)
			continue
		}
		log.Printf("[tenant-backup] shop=%s rows=%d bytes=%d counts=%s", ShopDirName(shop), st.Rows(), st.Bytes, formatCounts(st.Counts))
	}
	log.Printf("[tenant-backup] done: %d shops, %d failed", len(shops), failed)
	return failed
}

func formatCounts(m map[string]int64) string {
	var parts []string
	for _, t := range Tables {
		if n := m[t.Name]; n > 0 {
			parts = append(parts, fmt.Sprintf("%s:%d", t.Name, n))
		}
	}
	return strings.Join(parts, ",")
}

// Run blocks until ctx ends, backing up all shops every day at cfg.Hour:cfg.Minute.
func Run(ctx context.Context, pool *pgxpool.Pool, cfg Config) {
	if cfg.Location == nil {
		cfg.Location = time.Local
	}
	for {
		next := NextRun(time.Now(), cfg.Hour, cfg.Minute, cfg.Location)
		log.Printf("[tenant-backup] next run %s", next.Format(time.RFC3339))
		timer := time.NewTimer(time.Until(next))
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-timer.C:
		}
		BackupAll(ctx, pool, cfg, time.Now())
	}
}

// ConfigFromEnv reads TENANT_BACKUP_DIR (empty = disabled), TENANT_BACKUP_AT (HH:MM, default 03:40),
// TENANT_BACKUP_KEEP (default 14) and TENANT_BACKUP_AGE_RECIPIENT. enabled is false when no directory is set.
func ConfigFromEnv(getenv func(string) string) (cfg Config, enabled bool, err error) {
	cfg = Config{Dir: strings.TrimSpace(getenv("TENANT_BACKUP_DIR")), Hour: 3, Minute: 40, Location: time.Local, Keep: DefaultKeep,
		AgeRecipient: strings.TrimSpace(getenv("TENANT_BACKUP_AGE_RECIPIENT"))}
	if cfg.Dir == "" {
		return cfg, false, nil
	}
	if at := strings.TrimSpace(getenv("TENANT_BACKUP_AT")); at != "" {
		if cfg.Hour, cfg.Minute, err = ParseClock(at); err != nil {
			return cfg, false, fmt.Errorf("TENANT_BACKUP_AT: %w", err)
		}
	}
	if k := strings.TrimSpace(getenv("TENANT_BACKUP_KEEP")); k != "" {
		var n int
		if _, err := fmt.Sscanf(k, "%d", &n); err != nil || n < 1 || n > 3650 {
			return cfg, false, fmt.Errorf("TENANT_BACKUP_KEEP: invalid %q", k)
		}
		cfg.Keep = n
	}
	if cfg.AgeRecipient != "" {
		if _, err := age.ParseX25519Recipient(cfg.AgeRecipient); err != nil {
			return cfg, false, fmt.Errorf("TENANT_BACKUP_AGE_RECIPIENT: %w", err)
		}
	}
	return cfg, true, nil
}
