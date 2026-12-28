package handlers

import (
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/db"
)

const (
	authWindow       = 15 * time.Minute
	maxAuthBodyBytes = 4 << 10
)

// failLimiter counts FAILED attempts per key inside a sliding window.
type failLimiter struct {
	mu     sync.Mutex
	hits   map[string][]time.Time
	window time.Duration
}

func newFailLimiter(window time.Duration) *failLimiter {
	return &failLimiter{hits: map[string][]time.Time{}, window: window}
}

// blocked reports whether key has >= limit failures in the window, and how long until one expires.
func (l *failLimiter) blocked(key string, limit int) (bool, time.Duration) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	kept := l.hits[key][:0]
	for _, t := range l.hits[key] {
		if now.Sub(t) < l.window {
			kept = append(kept, t)
		}
	}
	if len(kept) == 0 {
		delete(l.hits, key)
		return false, 0
	}
	l.hits[key] = kept
	if len(kept) >= limit {
		return true, l.window - now.Sub(kept[len(kept)-limit])
	}
	return false, 0
}

// reserve atomically checks the key against limit and, when allowed, records an attempt in the same critical
// section. Callers reserve BEFORE doing the expensive / secret-dependent work and refund or reset on success, so
// parallel requests cannot all pass a check-then-act race. When refused it reports how long until a slot frees.
func (l *failLimiter) reserve(key string, limit int) (bool, time.Duration) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	kept := l.hits[key][:0]
	for _, t := range l.hits[key] {
		if now.Sub(t) < l.window {
			kept = append(kept, t)
		}
	}
	if len(kept) >= limit {
		l.hits[key] = kept
		return false, l.window - now.Sub(kept[len(kept)-limit])
	}
	l.hits[key] = append(kept, now)
	if len(l.hits) > 20000 { // bound memory under scanning
		for k, v := range l.hits {
			if len(v) == 0 || now.Sub(v[len(v)-1]) > l.window {
				delete(l.hits, k)
			}
		}
	}
	return true, 0
}

// refund drops the most recent attempt of key (a reservation that turned out to be legitimate).
func (l *failLimiter) refund(key string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if v := l.hits[key]; len(v) > 1 {
		l.hits[key] = v[:len(v)-1]
	} else {
		delete(l.hits, key)
	}
}

func (l *failLimiter) fail(key string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	l.hits[key] = append(l.hits[key], now)
	if len(l.hits) > 20000 { // bound memory under scanning
		for k, v := range l.hits {
			if len(v) == 0 || now.Sub(v[len(v)-1]) > l.window {
				delete(l.hits, k)
			}
		}
	}
}

func (l *failLimiter) reset(key string) {
	l.mu.Lock()
	delete(l.hits, key)
	l.mu.Unlock()
}

func (a *API) failures() *failLimiter {
	a.authInit.Do(func() { a.authFails = newFailLimiter(authWindow) })
	return a.authFails
}

func authErr(w http.ResponseWriter, status int, code string) {
	writeJSON(w, status, map[string]string{"error": code})
}

func (a *API) accountStore(w http.ResponseWriter) (db.AccountStore, bool) {
	if as, ok := a.Store.(db.AccountStore); ok && a.multiShop() {
		return as, true
	}
	authErr(w, http.StatusNotImplemented, "accounts_require_postgresql")
	return nil, false
}

type credentials struct {
	Phone     string `json:"phone"`
	Password  string `json:"password"`
	StoreName string `json:"store_name"`
	// Optional device description for the session minted by login / signup.
	DeviceID   string `json:"device_id"`
	DeviceName string `json:"device_name"`
	Kind       string `json:"kind"`
}

func readCredentials(w http.ResponseWriter, r *http.Request) (credentials, string, bool) {
	var c credentials
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(&c); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return c, "", false
	}
	phone, err := accounts.NormalizePhone(c.Phone)
	if err != nil {
		authErr(w, http.StatusBadRequest, "invalid_phone")
		return c, "", false
	}
	return c, phone, true
}

type registerShop struct {
	ShopID    string `json:"shop_id"`
	StoreName string `json:"store_name"`
}

func (a *API) handleAuthRegister(w http.ResponseWriter, r *http.Request) {
	as, ok := a.accountStore(w)
	if !ok {
		return
	}
	a.requireAuth(func(w http.ResponseWriter, r *http.Request) { a.authRegister(w, r, as) })(w, r)
}

func (a *API) authRegister(w http.ResponseWriter, r *http.Request, as db.AccountStore) {
	shop := db.ShopFrom(r.Context())
	if shop == "" || shop == db.DefaultShop { // no shop never stands in for one
		authErr(w, http.StatusBadRequest, "shop_not_supported")
		return
	}
	c, phone, ok := readCredentials(w, r)
	if !ok {
		return
	}
	if n := utf8.RuneCountInString(c.Password); n < accounts.MinPasswordLen || len(c.Password) > accounts.MaxPasswordLen*4 || n > accounts.MaxPasswordLen {
		authErr(w, http.StatusBadRequest, "invalid_password")
		return
	}
	storeName := strings.TrimSpace(c.StoreName)
	if utf8.RuneCountInString(storeName) > accounts.MaxStoreName || !utf8.ValidString(storeName) {
		authErr(w, http.StatusBadRequest, "invalid_store_name")
		return
	}
	att, ok := a.beginAuth(w, phone, r)
	if !ok {
		return
	}
	ctx := r.Context()
	acc, err := as.FindAccountByPhone(ctx, phone)
	switch {
	case errors.Is(err, db.ErrAccountNotFound):
		hash, herr, hok := a.hashPW(w, c.Password)
		if !hok {
			att.abort()
			return
		}
		if herr != nil {
			att.abort()
			authErr(w, http.StatusInternalServerError, "internal_error")
			return
		}
		acc, err = as.CreateAccount(ctx, phone, hash)
		if errors.Is(err, db.ErrPhoneTaken) { // lost a race: treat as existing
			if acc, err = as.FindAccountByPhone(ctx, phone); err == nil {
				match, vok := a.verifyPW(w, c.Password, acc.PasswordHash)
				if !vok {
					att.abort()
					return
				}
				if !match {
					authErr(w, http.StatusUnauthorized, "invalid_credentials")
					return
				}
			}
		}
	case err == nil:
		match, vok := a.verifyPW(w, c.Password, acc.PasswordHash)
		if !vok {
			att.abort()
			return
		}
		if !match {
			authErr(w, http.StatusUnauthorized, "invalid_credentials")
			return
		}
	}
	if err != nil {
		att.abort()
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	if err := as.LinkShop(ctx, acc.ID, shop, storeName); err != nil {
		att.abort()
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	att.success()
	list, err := as.ListAccountShops(ctx, acc.ID)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	shops := make([]registerShop, 0, len(list))
	for _, s := range list {
		shops = append(shops, registerShop{ShopID: s.ShopID, StoreName: s.StoreName})
	}
	writeJSON(w, http.StatusOK, map[string]any{"account_id": acc.ID, "phone": acc.Phone, "shops": shops})
}

type loginShop struct {
	ShopID    string `json:"shop_id"`
	StoreName string `json:"store_name"`
	SyncURL   string `json:"sync_url"`
	SyncToken string `json:"sync_token"`
}

// passwordLogin runs the shared login protocol (throttling reservation, argon2 semaphore, dummy hash for unknown
// phones) used by /auth/login and /web/auth/login. It answers every error itself; ok=false means the response is
// written. On success the attempt counters are released and the account's shops are returned.
func (a *API) passwordLogin(w http.ResponseWriter, r *http.Request, as db.AccountStore, phone, password string) (db.Account, []db.AccountShop, bool) {
	att, ok := a.beginAuth(w, phone, r)
	if !ok {
		return db.Account{}, nil, false
	}
	ctx := r.Context()
	acc, err := as.FindAccountByPhone(ctx, phone)
	if errors.Is(err, db.ErrAccountNotFound) {
		if !a.burnPW(w, password) {
			att.abort()
			return db.Account{}, nil, false
		}
		authErr(w, http.StatusUnauthorized, "invalid_credentials")
		return db.Account{}, nil, false
	}
	if err != nil {
		att.abort()
		authErr(w, http.StatusInternalServerError, "internal_error")
		return db.Account{}, nil, false
	}
	match, vok := a.verifyPW(w, password, acc.PasswordHash)
	if !vok {
		att.abort()
		return db.Account{}, nil, false
	}
	if !match {
		authErr(w, http.StatusUnauthorized, "invalid_credentials")
		return db.Account{}, nil, false
	}
	list, err := as.ListAccountShops(ctx, acc.ID)
	if err != nil {
		att.abort()
		authErr(w, http.StatusInternalServerError, "internal_error")
		return db.Account{}, nil, false
	}
	att.success()
	return acc, list, true
}

func (a *API) handleAuthLogin(w http.ResponseWriter, r *http.Request) {
	as, ok := a.accountStore(w)
	if !ok {
		return
	}
	if a.License == nil {
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
		return
	}
	c, phone, ok := readCredentials(w, r)
	if !ok {
		return
	}
	dev, derr := parseDevice(c.DeviceID, c.DeviceName, c.Kind)
	if derr != nil {
		authErr(w, http.StatusBadRequest, "invalid_device_id")
		return
	}
	acc, list, ok := a.passwordLogin(w, r, as, phone, c.Password)
	if !ok {
		return
	}
	ctx := r.Context()
	shops := make([]loginShop, 0, len(list))
	var mintErr error
	for _, s := range list {
		// Revoked / expired / blocked / unknown-to-registry shops are omitted (same check that gates sync).
		if a.License.CheckShop(s.ShopID) != nil {
			continue
		}
		tok, err := a.mintToken(ctx, s.ShopID, dev, "login", maskIP(a.clientIP(r)))
		if err != nil {
			mintErr = err
			continue
		}
		shops = append(shops, loginShop{ShopID: s.ShopID, StoreName: s.StoreName, SyncURL: a.PublicBaseURL, SyncToken: tok})
	}
	if len(shops) == 0 && mintErr != nil && writeMintError(w, mintErr) {
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"phone": acc.Phone, "shops": shops})
}
