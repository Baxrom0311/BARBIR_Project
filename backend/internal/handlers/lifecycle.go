package handlers

import (
	"compress/gzip"
	"context"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/tenantbackup"
)

// Data lifecycle: owner self-service export (data portability), vendor tenant deletion after a 30-day window,
// and the sync_log retention janitor (docs/ops/RLS-ROLLOUT.md, docs/ops/README.md).

const (
	exportLinkTTL      = 15 * time.Minute
	exportJobTimeout   = 30 * time.Minute
	exportParallelJobs = 2
	exportJanitorEvery = time.Hour
	exportDownloadTime = 30 * time.Minute // write deadline of one download (the server default is 15s)
	syncLogJanitorFreq = 6 * time.Hour
	syncLogBatch       = 5000
)

func (a *API) exportSetup() {
	a.exportInit.Do(func() {
		if k := strings.TrimSpace(a.ExportSigningKey); k != "" {
			a.exportKey = []byte(k)
		} else {
			b := make([]byte, 32)
			if _, err := rand.Read(b); err != nil {
				// crypto/rand never fails on supported platforms; a time-derived key still beats none
				b = []byte(strconv.FormatInt(time.Now().UnixNano(), 36))
			}
			a.exportKey = b
		}
		a.exportSem = make(chan struct{}, exportParallelJobs)
	})
}

func (a *API) nowExport() time.Time {
	if a.exportNow != nil {
		return a.exportNow()
	}
	return time.Now()
}

// exportStore returns the PostgreSQL store when exports are available, answering the error itself otherwise.
func (a *API) exportStore(w http.ResponseWriter) (*db.Store, bool) {
	pg, ok := a.Store.(*db.Store)
	if !ok || pg == nil {
		authErr(w, http.StatusNotImplemented, "export_requires_postgresql")
		return nil, false
	}
	if strings.TrimSpace(a.ExportDir) == "" {
		authErr(w, http.StatusServiceUnavailable, "export_disabled")
		return nil, false
	}
	return pg, true
}

func (a *API) exportShopDir(shop string) string {
	return filepath.Join(a.ExportDir, "shops", tenantbackup.ShopDirName(shop))
}

func (a *API) syncLogArchiveDir(shop string) string {
	return filepath.Join(a.ExportDir, "sync_log_archive", tenantbackup.ShopDirName(shop))
}

func (a *API) exportSig(shop, id string, exp int64) string {
	m := hmac.New(sha256.New, a.exportKey)
	fmt.Fprintf(m, "export\x00%s\x00%s\x00%d", shop, id, exp)
	return hex.EncodeToString(m.Sum(nil))
}

// exportLink is the signed download URL of a finished export (valid exportLinkTTL).
func (a *API) exportLink(shop, id string, now time.Time) (string, time.Time) {
	exp := now.Add(exportLinkTTL).Truncate(time.Second)
	q := url.Values{}
	q.Set("exp", strconv.FormatInt(exp.Unix(), 10))
	q.Set("sig", a.exportSig(shop, id, exp.Unix()))
	path := "/api/v1/web/shops/" + url.PathEscape(shop) + "/export/" + url.PathEscape(id) + "/download?" + q.Encode()
	return strings.TrimRight(a.PublicBaseURL, "/") + path, exp
}

type exportJSON struct {
	ID                string `json:"id"`
	Status            string `json:"status"`
	CreatedAt         string `json:"created_at"`
	FinishedAt        string `json:"finished_at,omitempty"`
	ExpiresAt         string `json:"expires_at"`
	Bytes             int64  `json:"bytes"`
	Rows              int64  `json:"rows"`
	Error             string `json:"error,omitempty"`
	DownloadURL       string `json:"download_url,omitempty"`
	DownloadExpiresAt string `json:"download_expires_at,omitempty"`
}

func (a *API) exportView(e db.ShopExport) exportJSON {
	out := exportJSON{
		ID: e.ID, Status: e.Status, Bytes: e.Bytes, Rows: e.Rows, Error: e.Error,
		CreatedAt: e.CreatedAt.UTC().Format(time.RFC3339), ExpiresAt: e.ExpiresAt.UTC().Format(time.RFC3339),
	}
	if e.FinishedAt != nil {
		out.FinishedAt = e.FinishedAt.UTC().Format(time.RFC3339)
	}
	if e.Status == db.ExportDone {
		link, exp := a.exportLink(e.ShopID, e.ID, a.nowExport())
		out.DownloadURL, out.DownloadExpiresAt = link, exp.UTC().Format(time.RFC3339)
	}
	return out
}

// handleWebExportStart: POST /api/v1/web/shops/{shop_id}/export - start an async export of one of the
// account's shops (202). One unfinished job per shop (409 export_in_progress).
func (a *API) handleWebExportStart(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	pg, ok := a.exportStore(w)
	if !ok {
		return
	}
	a.exportSetup()
	job, err := pg.CreateShopExport(ctx, "account:"+s.AccountID, a.nowExport())
	if errors.Is(err, db.ErrExportBusy) {
		authErr(w, http.StatusConflict, "export_in_progress")
		return
	}
	if err != nil {
		log.Printf("[export] start %s: %v", db.ShopFrom(ctx), err)
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	go a.runShopExport(pg, job.ShopID, job.ID)
	writeJSON(w, http.StatusAccepted, a.exportView(job))
}

// handleWebExportStatus: GET /api/v1/web/shops/{shop_id}/export/{id} - job state; a finished job carries a
// fresh signed download link.
func (a *API) handleWebExportStatus(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	pg, ok := a.exportStore(w)
	if !ok {
		return
	}
	a.exportSetup()
	job, err := pg.GetShopExport(ctx, r.PathValue("id"))
	if errors.Is(err, db.ErrExportNotFound) {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	writeJSON(w, http.StatusOK, a.exportView(job))
}

// handleExportDownload: GET /api/v1/web/shops/{shop_id}/export/{id}/download?exp=&sig= - the ZIP. The HMAC
// over (shop, id, exp) is the credential; a bad, foreign or expired link answers 404.
func (a *API) handleExportDownload(w http.ResponseWriter, r *http.Request) {
	pg, ok := a.exportStore(w)
	if !ok {
		return
	}
	a.exportSetup()
	shop, id := r.PathValue("shop_id"), r.PathValue("id")
	exp, err := strconv.ParseInt(r.URL.Query().Get("exp"), 10, 64)
	sig := r.URL.Query().Get("sig")
	if err != nil || shop == "" || len(shop) > maxShopIDLen || !utf8.ValidString(shop) || a.nowExport().Unix() > exp ||
		!hmac.Equal([]byte(sig), []byte(a.exportSig(shop, id, exp))) {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	job, err := pg.GetShopExport(db.WithShop(r.Context(), shop), id)
	if err != nil || job.Status != db.ExportDone || job.FileName == "" || strings.ContainsAny(job.FileName, `/\`) {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	f, err := os.Open(filepath.Join(a.exportShopDir(shop), job.FileName))
	if err != nil {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	defer f.Close()
	fi, err := f.Stat()
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	_ = http.NewResponseController(w).SetWriteDeadline(time.Now().Add(exportDownloadTime))
	name := "bari-biz-eksport-" + job.CreatedAt.UTC().Format("2006-01-02") + ".zip"
	w.Header().Set("Content-Type", "application/zip")
	w.Header().Set("Content-Disposition", `attachment; filename="`+name+`"`)
	w.Header().Set("Cache-Control", "no-store")
	http.ServeContent(w, r, name, fi.ModTime(), f)
}

// runShopExport builds the ZIP of one job (bounded parallelism) and records the outcome.
func (a *API) runShopExport(pg *db.Store, shop, id string) {
	a.exportSetup()
	a.exportSem <- struct{}{}
	defer func() { <-a.exportSem }()
	ctx, cancel := context.WithTimeout(db.WithShop(context.Background(), shop), exportJobTimeout)
	defer cancel()
	fail := func(err error) {
		log.Printf("[export] %s/%s failed: %v", shop, id, err)
		if ferr := pg.FinishShopExport(context.WithoutCancel(ctx), id, false, "", 0, 0, "export_failed", a.nowExport()); ferr != nil {
			log.Printf("[export] %s/%s: state not saved: %v", shop, id, ferr)
		}
	}
	if err := pg.SetShopExportRunning(ctx, id); err != nil {
		fail(err)
		return
	}
	dir := a.exportShopDir(shop)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		fail(err)
		return
	}
	tmp, err := os.CreateTemp(dir, ".tmp-*.zip")
	if err != nil {
		fail(err)
		return
	}
	tmpName := tmp.Name()
	st, err := tenantbackup.WriteExportZip(ctx, pg.Pool(), shop, dir, tmp)
	if err == nil {
		err = tmp.Sync()
	}
	if cerr := tmp.Close(); err == nil {
		err = cerr
	}
	final := id + ".zip"
	if err == nil {
		err = os.Rename(tmpName, filepath.Join(dir, final))
	}
	if err != nil {
		_ = os.Remove(tmpName)
		fail(err)
		return
	}
	var size int64
	if fi, serr := os.Stat(filepath.Join(dir, final)); serr == nil {
		size = fi.Size()
	}
	if err := pg.FinishShopExport(ctx, id, true, final, size, st.Rows(), "", a.nowExport()); err != nil {
		log.Printf("[export] %s/%s: state not saved: %v", shop, id, err)
		return
	}
	log.Printf("[export] %s/%s: %d rows, %d bytes", shop, id, st.Rows(), size)
}

// RunExportJanitor removes expired export ZIPs and marks jobs interrupted by a restart failed, every hour
// until ctx ends. A no-op without PostgreSQL or EXPORT_DIR.
func (a *API) RunExportJanitor(ctx context.Context) {
	st, ok := a.Store.(db.ExportStore)
	if !ok || strings.TrimSpace(a.ExportDir) == "" {
		return
	}
	run := func() {
		now := a.nowExport()
		if n, err := st.FailStaleShopExports(ctx, now.Add(-exportJobTimeout*2)); err != nil {
			log.Printf("[export] janitor: %v", err)
		} else if n > 0 {
			log.Printf("[export] janitor: %d interrupted export(s) marked failed", n)
		}
		list, err := st.ExpiredShopExports(ctx, now)
		if err != nil {
			log.Printf("[export] janitor: %v", err)
			return
		}
		for _, e := range list {
			if e.FileName != "" && !strings.ContainsAny(e.FileName, `/\`) {
				if err := os.Remove(filepath.Join(a.exportShopDir(e.ShopID), e.FileName)); err != nil && !errors.Is(err, os.ErrNotExist) {
					log.Printf("[export] janitor: %v", err)
					continue
				}
			}
			if err := st.DeleteShopExport(ctx, e.ShopID, e.ID); err != nil {
				log.Printf("[export] janitor: %v", err)
			}
		}
	}
	run()
	t := time.NewTicker(exportJanitorEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			run()
		}
	}
}

// RunSyncLogRetention (SYNC_LOG_RETENTION_DAYS > 0) archives sync_log rows older than the retention to the
// export store (gzip NDJSON per batch, fsynced) and only then deletes them; rows above the lowest kassa pull
// cursor of a shop are never touched. Runs at start and every 6 hours until ctx ends. Off without
// PostgreSQL, without EXPORT_DIR (nowhere to archive) or with 0 days.
func (a *API) RunSyncLogRetention(ctx context.Context) {
	days := a.SyncLogRetentionDays
	if days <= 0 {
		return
	}
	st, ok := a.Store.(db.SyncLogRetentionStore)
	if !ok {
		log.Printf("[sync_log] retention O'CHIQ: PostgreSQL kerak")
		return
	}
	if strings.TrimSpace(a.ExportDir) == "" {
		log.Printf("[sync_log] retention O'CHIQ: EXPORT_DIR berilmagan (o'chirishdan oldin arxivlash shart)")
		return
	}
	run := func() {
		cutoff := time.Now().Add(-time.Duration(days) * 24 * time.Hour)
		shops, err := st.SyncLogShops(ctx)
		if err != nil {
			log.Printf("[sync_log] retention: %v", err)
			return
		}
		var total int64
		for _, shop := range shops {
			if ctx.Err() != nil {
				return
			}
			n, err := st.PruneSyncLog(ctx, shop, cutoff, syncLogBatch, a.archiveSyncLog)
			total += n
			if err != nil {
				log.Printf("[sync_log] retention %s: %v", shop, err)
			}
		}
		if total > 0 {
			log.Printf("[sync_log] retention: %d rows older than %d days archived and removed", total, days)
		}
	}
	run()
	t := time.NewTicker(syncLogJanitorFreq)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			run()
		}
	}
}

// archiveSyncLog writes one batch to <EXPORT_DIR>/sync_log_archive/<shop>/<first>-<last>.ndjson.gz (temp file,
// fsync, rename, directory fsync) so the rows are durable before the caller deletes them.
func (a *API) archiveSyncLog(shop string, first, last int64, lines [][]byte) error {
	dir := a.syncLogArchiveDir(shop)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".tmp-*")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	gz := gzip.NewWriter(tmp)
	for _, l := range lines {
		if _, err = gz.Write(l); err == nil {
			_, err = gz.Write([]byte{'\n'})
		}
		if err != nil {
			break
		}
	}
	if err == nil {
		err = gz.Close()
	}
	if err == nil {
		err = tmp.Sync()
	}
	if cerr := tmp.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		err = os.Rename(tmpName, filepath.Join(dir, fmt.Sprintf("%020d-%020d.ndjson.gz", first, last)))
	}
	if err != nil {
		_ = os.Remove(tmpName)
		return err
	}
	if d, derr := os.Open(dir); derr == nil {
		_ = d.Sync()
		_ = d.Close()
	}
	return nil
}

// ---- vendor admin: tenant deletion ----

func (a *API) tenantLifecycle(w http.ResponseWriter, r *http.Request) (db.TenantLifecycleStore, string, bool) {
	st, ok := a.Store.(db.TenantLifecycleStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "tenants_require_postgresql"})
		return nil, "", false
	}
	shop := strings.TrimSpace(r.PathValue("shop"))
	if shop == "" || len(shop) > maxShopIDLen || !utf8.ValidString(shop) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_shop"})
		return nil, "", false
	}
	return st, shop, true
}

type adminLifecycleBody struct {
	Reason  string `json:"reason"`
	Confirm string `json:"confirm"`
}

func readAdminLifecycleBody(w http.ResponseWriter, r *http.Request) (adminLifecycleBody, bool) {
	var b adminLifecycleBody
	if r.Body == nil || r.ContentLength == 0 {
		return b, true
	}
	r.Body = http.MaxBytesReader(w, r.Body, 8<<10)
	if err := json.NewDecoder(r.Body).Decode(&b); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return b, false
	}
	b.Reason, _ = cleanText(b.Reason, 500)
	return b, true
}

func (a *API) adminAuditDetails(r *http.Request, reason string) map[string]any {
	return map[string]any{"ip": maskIP(a.clientIP(r)), "reason": reason}
}

// lifecycleActor is the audit actor of a tenant lifecycle call: the admin gate's principal ("admin:<email>" or
// "token"), else adminActor (billing.go).
func lifecycleActor(r *http.Request) string {
	if p := adminFrom(r.Context()); p != nil && p.Actor != "" {
		return p.Actor
	}
	return adminActor
}

// lifecycleAudited tells the admin gate that the store already wrote the audit entry in its transaction.
func lifecycleAudited(r *http.Request) {
	if p := adminFrom(r.Context()); p != nil {
		p.audit.done = true
	}
}

func tenantLifecycleErr(w http.ResponseWriter, d db.TenantDeletion, err error) {
	switch {
	case errors.Is(err, db.ErrTenantNotFound):
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "tenant_not_found"})
	case errors.Is(err, db.ErrTenantPurged):
		writeJSON(w, http.StatusConflict, map[string]any{"error": "tenant_already_purged", "tenant": d})
	case errors.Is(err, db.ErrDeletionNotAsked):
		writeJSON(w, http.StatusConflict, map[string]any{"error": "deletion_not_requested", "tenant": d})
	case errors.Is(err, db.ErrPurgeWindowNotOver):
		writeJSON(w, http.StatusConflict, map[string]any{"error": "purge_window_not_over", "tenant": d})
	default:
		log.Printf("[admin] tenant lifecycle: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
	}
}

// handleAdminTenantDeletionRequest: POST /api/v1/admin/tenants/{shop}/deletion - status churned, the 30-day
// window starts (an earlier request keeps its date).
func (a *API) handleAdminTenantDeletionRequest(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.tenantLifecycle(w, r)
	if !ok {
		return
	}
	b, ok := readAdminLifecycleBody(w, r)
	if !ok {
		return
	}
	d, err := st.RequestTenantDeletion(r.Context(), shop, lifecycleActor(r), a.adminAuditDetails(r, b.Reason), time.Now())
	if err != nil {
		tenantLifecycleErr(w, d, err)
		return
	}
	lifecycleAudited(r)
	writeJSON(w, http.StatusOK, map[string]any{"tenant": d})
}

// handleAdminTenantDeletionCancel: DELETE /api/v1/admin/tenants/{shop}/deletion - back to active.
func (a *API) handleAdminTenantDeletionCancel(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.tenantLifecycle(w, r)
	if !ok {
		return
	}
	b, ok := readAdminLifecycleBody(w, r)
	if !ok {
		return
	}
	d, err := st.CancelTenantDeletion(r.Context(), shop, lifecycleActor(r), a.adminAuditDetails(r, b.Reason))
	if err != nil {
		tenantLifecycleErr(w, d, err)
		return
	}
	lifecycleAudited(r)
	writeJSON(w, http.StatusOK, map[string]any{"tenant": d})
}

// handleAdminTenantPurge: POST /api/v1/admin/tenants/{shop}/purge {"confirm":"<shop>"} - delete every row of
// the shop once the window is over, plus its export ZIPs and sync_log archives. Irreversible.
func (a *API) handleAdminTenantPurge(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.tenantLifecycle(w, r)
	if !ok {
		return
	}
	b, ok := readAdminLifecycleBody(w, r)
	if !ok {
		return
	}
	if b.Confirm != shop {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "confirm_mismatch"})
		return
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), 10*time.Minute)
	defer cancel()
	d, counts, err := st.PurgeTenant(ctx, shop, lifecycleActor(r), a.adminAuditDetails(r, b.Reason), time.Now())
	if err != nil {
		tenantLifecycleErr(w, d, err)
		return
	}
	lifecycleAudited(r)
	if strings.TrimSpace(a.ExportDir) != "" {
		for _, dir := range []string{a.exportShopDir(shop), a.syncLogArchiveDir(shop)} {
			if err := os.RemoveAll(dir); err != nil {
				log.Printf("[admin] purge %s: %s not removed: %v", shop, dir, err)
			}
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{"tenant": d, "deleted": counts})
}
