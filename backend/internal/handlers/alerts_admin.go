package handlers

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/alerts"
	"github.com/Vafoyev/baribr-backend/internal/db"
)

// Vendor alert admin API (GET /api/v1/admin/alerts, POST /api/v1/admin/alerts/{id}/ack, GET /api/v1/admin/fleet).
// Protected by LICENSE_ADMIN_TOKEN for now (same token, limiter and fail-closed rule as the license admin API,
// but it does not need the license registry). PostgreSQL only.

const (
	alertsListDefault = 200
	alertsListMax     = 1000
	alertAckMaxBody   = 1 << 10
)

// requireAdminToken checks LICENSE_ADMIN_TOKEN like requireLicenseAdmin, without requiring the license service.
func (a *API) requireAdminToken(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		want := strings.TrimSpace(a.LicenseAdminToken)
		if len(want) < MinAdminTokenLen { // fail closed until a strong token is configured
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "license_admin_disabled"})
			return
		}
		key := "a:" + a.clientKey(r)
		f := a.signup().admin
		if ok, wait := f.reserve(key, adminMaxFailsPer15Min); !ok {
			tooMany(w, wait)
			return
		}
		got := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		if subtle.ConstantTimeCompare([]byte(got), []byte(want)) != 1 {
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "unauthorized"})
			return
		}
		f.refund(key)
		next(w, r)
	}
}

// alertStore returns the alerts store over the PostgreSQL pool, answering 501 itself otherwise.
func (a *API) alertStore(w http.ResponseWriter) (*alerts.Store, bool) {
	if pg, ok := a.Store.(*db.Store); ok && pg != nil && pg.Pool() != nil {
		return alerts.NewStore(pg.Pool()), true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "alerts_require_postgresql"})
	return nil, false
}

// recordSyncRejections counts the rejected events of one push for the sync_rejected_spike rule. Best effort,
// off the request path; PostgreSQL only.
func (a *API) recordSyncRejections(ctx context.Context, deviceID string, n int) {
	pg, ok := a.Store.(*db.Store)
	if !ok || pg == nil || n <= 0 {
		return
	}
	shop := db.ShopFrom(ctx)
	go func() {
		cctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		if err := alerts.RecordRejections(cctx, pg.Pool(), shop, deviceID, n); err != nil {
			log.Printf("[alerts] record rejections: %v", err)
		}
	}()
}

// handleAdminAlerts: GET /api/v1/admin/alerts?status=open|resolved|all&shop_id=&limit=
func (a *API) handleAdminAlerts(w http.ResponseWriter, r *http.Request) {
	st, ok := a.alertStore(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	status := strings.TrimSpace(q.Get("status"))
	if status == "" {
		status = "open"
	}
	if status != "open" && status != "resolved" && status != "all" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_status"})
		return
	}
	limit := alertsListDefault
	if raw := strings.TrimSpace(q.Get("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_limit"})
			return
		}
		limit = min(n, alertsListMax)
	}
	shop := strings.TrimSpace(q.Get("shop_id"))
	if len(shop) > 128 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_shop_id"})
		return
	}
	list, err := st.List(r.Context(), status, shop, limit)
	if err != nil {
		log.Printf("[alerts] list failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	names := a.alertShopNames(r.Context())
	for i := range list {
		list[i].ShopName = names[list[i].ShopID]
	}
	if list == nil {
		list = []alerts.Alert{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"status": status, "alerts": list})
}

// handleAdminAckAlert: POST /api/v1/admin/alerts/{id}/ack with an optional {"by": "name"}.
func (a *API) handleAdminAckAlert(w http.ResponseWriter, r *http.Request) {
	st, ok := a.alertStore(w)
	if !ok {
		return
	}
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err != nil || id < 1 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_id"})
		return
	}
	var body struct {
		By string `json:"by"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, alertAckMaxBody)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil && !errors.Is(err, io.EOF) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_body"})
		return
	}
	by := hbText(body.By, 64)
	if by == "" {
		by = "admin"
	}
	al, err := st.Ack(r.Context(), id, by)
	if errors.Is(err, alerts.ErrNotFound) {
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "alert_not_found"})
		return
	}
	if err != nil {
		log.Printf("[alerts] ack %d failed: %v", id, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	al.ShopName = a.alertShopNames(r.Context())[al.ShopID]
	writeJSON(w, http.StatusOK, al)
}

func (a *API) alertShopNames(ctx context.Context) map[string]string {
	st, ok := a.Store.(*db.Store)
	if !ok || st == nil {
		return map[string]string{}
	}
	names, err := alerts.NewStore(st.Pool()).ShopNames(ctx)
	if err != nil {
		log.Printf("[alerts] shop names: %v", err)
		return map[string]string{}
	}
	return names
}

type fleetDevice struct {
	DeviceID     string     `json:"device_id"`
	KassaNo      int        `json:"kassa_no"`
	Kind         string     `json:"kind"` // kassa | other
	Version      string     `json:"version"`
	FirstSeen    *time.Time `json:"first_seen"`
	LastSeen     *time.Time `json:"last_seen"`
	HeartbeatAt  *time.Time `json:"heartbeat_at"`
	Pending      int64      `json:"pending"`
	Failed       int64      `json:"failed"`
	LastBackupAt string     `json:"last_backup_at"`
	QuickCheckOK *bool      `json:"quick_check_ok"`
	Revoked      bool       `json:"revoked"`
}

type fleetLicense struct {
	State    string     `json:"state"`
	Plan     string     `json:"plan"`
	EndsAt   *time.Time `json:"ends_at"`
	DaysLeft *int       `json:"days_left"`
}

type fleetShop struct {
	ShopID     string         `json:"shop_id"`
	Name       string         `json:"name"`
	LastSeen   *time.Time     `json:"last_seen"`
	Devices    []fleetDevice  `json:"devices"`
	Versions   []string       `json:"versions"`
	OpenAlerts map[string]int `json:"open_alerts"`
	License    *fleetLicense  `json:"license,omitempty"`
}

func optTime(t time.Time) *time.Time {
	if t.IsZero() {
		return nil
	}
	u := t.UTC()
	return &u
}

// handleAdminFleet: GET /api/v1/admin/fleet - every shop with its devices, last activity, versions and open
// alert counts (no personal data: shop names, ids and technical counters only).
func (a *API) handleAdminFleet(w http.ResponseWriter, r *http.Request) {
	st, ok := a.alertStore(w)
	if !ok {
		return
	}
	ctx := r.Context()
	devs, err := st.Devices(ctx, 0)
	if err != nil {
		log.Printf("[alerts] fleet devices failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	counts, err := st.OpenCounts(ctx)
	if err != nil {
		log.Printf("[alerts] fleet counts failed: %v", err)
		counts = map[string]map[string]int{}
	}
	names := a.alertShopNames(ctx)
	shops := map[string]*fleetShop{}
	versions := map[string]map[string]bool{}
	for _, d := range devs {
		s := shops[d.ShopID]
		if s == nil {
			s = &fleetShop{ShopID: d.ShopID, Name: names[d.ShopID], Devices: []fleetDevice{}}
			shops[d.ShopID] = s
			versions[d.ShopID] = map[string]bool{}
		}
		kind := "other"
		if d.IsKassa() {
			kind = "kassa"
		}
		s.Devices = append(s.Devices, fleetDevice{
			DeviceID: d.DeviceID, KassaNo: d.KassaNo, Kind: kind, Version: d.Version,
			FirstSeen: optTime(d.FirstSeen), LastSeen: optTime(d.LastSeen), HeartbeatAt: optTime(d.HeartbeatAt),
			Pending: d.Pending, Failed: d.Failed, LastBackupAt: d.LastBackupAt, QuickCheckOK: d.QuickCheckOK, Revoked: d.Revoked,
		})
		if !d.LastSeen.IsZero() && !d.Revoked && (s.LastSeen == nil || d.LastSeen.After(*s.LastSeen)) {
			s.LastSeen = optTime(d.LastSeen)
		}
		if d.Version != "" {
			versions[d.ShopID][d.Version] = true
		}
	}
	// Shops that only have server-side alerts (or lost all devices) still show up with their counts.
	for shop := range counts {
		if shop != "" && shops[shop] == nil {
			shops[shop] = &fleetShop{ShopID: shop, Name: names[shop], Devices: []fleetDevice{}}
		}
	}
	out := make([]fleetShop, 0, len(shops))
	for id, s := range shops {
		s.Versions = make([]string, 0, len(versions[id]))
		for v := range versions[id] {
			s.Versions = append(s.Versions, v)
		}
		sort.Strings(s.Versions)
		s.OpenAlerts = map[string]int{alerts.SevCritical: 0, alerts.SevWarn: 0, alerts.SevInfo: 0}
		for sev, n := range counts[id] {
			s.OpenAlerts[sev] = n
		}
		if a.License != nil {
			info := a.License.ShopInfo(id)
			s.License = &fleetLicense{State: info.State, Plan: info.Plan, EndsAt: info.EndsAt, DaysLeft: info.DaysLeft}
		}
		out = append(out, *s)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].ShopID < out[j].ShopID })
	server := counts[""]
	if server == nil {
		server = map[string]int{}
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"generated_at":       time.Now().UTC().Format(time.RFC3339),
		"shops":              out,
		"server_open_alerts": server,
	})
}
