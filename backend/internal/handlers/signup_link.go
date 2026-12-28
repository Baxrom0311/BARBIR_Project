package handlers

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/db"
)

const (
	linkAlphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789" // no 0/O/1/I; 32 symbols so byte&31 is unbiased
	linkCodeLen  = 8
	linkTTL      = 45 * time.Second
	linkMaxLive  = 5

	signupMaxPerIP    = 5
	signupMaxPerPhone = 3
	signupGlobalMax   = 200 // all signups of the server per hour
	signupWindow      = time.Hour
	claimMaxPerMinute = 10
	claimMaxPerHour   = 60
	minStoreName      = 2
)

// hitLimiter counts EVERY attempt per key in a sliding window (unlike failLimiter, which counts failures).
type hitLimiter struct {
	mu     sync.Mutex
	hits   map[string][]time.Time
	window time.Duration
}

func newHitLimiter(w time.Duration) *hitLimiter {
	return &hitLimiter{hits: map[string][]time.Time{}, window: w}
}

// take records one hit unless the key is already at its limit; it reports whether the hit was allowed and,
// when not, how long until a slot frees.
func (l *hitLimiter) take(key string, limit int) (bool, time.Duration) {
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

func tooMany(w http.ResponseWriter, wait time.Duration) {
	w.Header().Set("Retry-After", strconv.Itoa(int(wait.Seconds())+1))
	authErr(w, http.StatusTooManyRequests, "too_many_attempts")
}

// linkCodes holds live device-link codes IN MEMORY. This is deliberate and only correct for a SINGLE server
// instance: with several instances behind a load balancer an offer and its claim could land on different
// processes. Codes live 45 s, so a restart merely invalidates the few in flight. Only the SHA-256 of the
// normalized code is the map key; the code itself is never stored or logged.
type linkCodes struct {
	mu  sync.Mutex
	m   map[[32]byte]linkEntry
	now func() time.Time
	ttl time.Duration
}

type linkEntry struct {
	shop    string
	created time.Time
	expires time.Time
}

func newLinkCodes() *linkCodes {
	return &linkCodes{m: map[[32]byte]linkEntry{}, now: time.Now, ttl: linkTTL}
}

// startJanitor drops expired codes until the process ends (the API is a single long-lived instance).
func (c *linkCodes) startJanitor() {
	go func() {
		for range time.Tick(30 * time.Second) {
			c.mu.Lock()
			c.purgeLocked()
			c.mu.Unlock()
		}
	}()
}

func (c *linkCodes) purgeLocked() {
	now := c.now()
	for k, e := range c.m {
		if !now.Before(e.expires) {
			delete(c.m, k)
		}
	}
}

func normalizeLinkCode(in string) string {
	var b strings.Builder
	for _, r := range strings.ToUpper(in) {
		if r != ' ' && r != '-' {
			b.WriteRune(r)
		}
	}
	return b.String()
}

func linkKey(norm string) [32]byte { return sha256.Sum256([]byte(norm)) }

func newLinkCode() (string, error) {
	var raw [linkCodeLen]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return "", err
	}
	out := make([]byte, linkCodeLen)
	for i, b := range raw {
		out[i] = linkAlphabet[b&31]
	}
	return string(out), nil
}

// offer creates a code for shop, dropping the oldest live ones beyond linkMaxLive.
func (c *linkCodes) offer(shop string) (string, error) {
	for try := 0; try < 5; try++ {
		code, err := newLinkCode()
		if err != nil {
			return "", err
		}
		key := linkKey(code)
		c.mu.Lock()
		if _, clash := c.m[key]; clash {
			c.mu.Unlock()
			continue
		}
		c.purgeLocked()
		type kv struct {
			k [32]byte
			e linkEntry
		}
		var mine []kv
		for k, e := range c.m {
			if e.shop == shop {
				mine = append(mine, kv{k, e})
			}
		}
		if len(mine) >= linkMaxLive {
			sort.Slice(mine, func(i, j int) bool { return mine[i].e.created.Before(mine[j].e.created) })
			for _, x := range mine[:len(mine)-linkMaxLive+1] {
				delete(c.m, x.k)
			}
		}
		now := c.now()
		c.m[key] = linkEntry{shop: shop, created: now, expires: now.Add(c.ttl)}
		c.mu.Unlock()
		return code, nil
	}
	return "", errors.New("link code generation failed")
}

// consume atomically removes a live code and returns its shop (single use, safe under concurrent claims).
func (c *linkCodes) consume(norm string) (string, bool) {
	key := linkKey(norm)
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.m[key]
	if !ok {
		return "", false
	}
	delete(c.m, key)
	if !c.now().Before(e.expires) {
		return "", false
	}
	return e.shop, true
}

type signupState struct {
	signupIP  *hitLimiter
	signupTel *hitLimiter
	signupAll *hitLimiter
	push      *hitLimiter
	crash     *hitLimiter
	admin     *failLimiter
	claimMin  *hitLimiter
	claimHour *hitLimiter
	codes     *linkCodes
	qr        *qrStore
	qrStart   *hitLimiter
	qrPoll    *hitLimiter
	qrPhone   *hitLimiter
}

func (a *API) signup() *signupState {
	a.signupInit.Do(func() {
		a.signupSt = &signupState{
			signupIP:  newHitLimiter(signupWindow),
			signupTel: newHitLimiter(signupWindow),
			signupAll: newHitLimiter(time.Hour),
			push:      newHitLimiter(time.Minute),
			crash:     newHitLimiter(time.Hour),
			admin:     newFailLimiter(authWindow),
			claimMin:  newHitLimiter(time.Minute),
			claimHour: newHitLimiter(time.Hour),
			codes:     newLinkCodes(),
			qr:        newQRStore(),
			qrStart:   newHitLimiter(time.Minute),
			qrPoll:    newHitLimiter(time.Minute),
			qrPhone:   newHitLimiter(time.Minute),
		}
		a.signupSt.codes.startJanitor()
		a.signupSt.qr.startJanitor()
	})
	return a.signupSt
}

func validPassword(p string) bool {
	n := utf8.RuneCountInString(p)
	return n >= accounts.MinPasswordLen && n <= accounts.MaxPasswordLen && len(p) <= accounts.MaxPasswordLen*4
}

// signupStores returns the stores signup needs, or answers 501 / 503.
func (a *API) signupStores(w http.ResponseWriter) (db.AccountStore, db.SignupStore, bool) {
	as, ok := a.accountStore(w)
	if !ok {
		return nil, nil, false
	}
	ss, ok := a.Store.(db.SignupStore)
	if !ok {
		authErr(w, http.StatusNotImplemented, "accounts_require_postgresql")
		return nil, nil, false
	}
	if a.License == nil || a.License.ShopTokenKey() == nil {
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
		return nil, nil, false
	}
	return as, ss, true
}

// validSignupFields checks the password and store name of a signup; it answers 400 itself.
func validSignupFields(w http.ResponseWriter, c credentials) (storeName string, ok bool) {
	if !validPassword(c.Password) {
		authErr(w, http.StatusBadRequest, "invalid_password")
		return "", false
	}
	storeName = strings.TrimSpace(c.StoreName)
	if n := utf8.RuneCountInString(storeName); n < minStoreName || n > accounts.MaxStoreName || !utf8.ValidString(storeName) {
		authErr(w, http.StatusBadRequest, "invalid_store_name")
		return "", false
	}
	return storeName, true
}

// createSignup applies every signup limit and atomically creates the account with a fresh trial shop. It
// answers every error itself; ok=false means the response is written.
func (a *API) createSignup(w http.ResponseWriter, r *http.Request, as db.AccountStore, ss db.SignupStore, phone, password, storeName string) (acc db.Account, shopID string, ok bool) {
	st := a.signup()
	ip := a.clientIP(r)
	if ok, wait := st.signupAll.take("all", signupGlobalMax); !ok {
		tooMany(w, wait)
		return acc, "", false
	}
	if ok, wait := st.signupIP.take("i:"+a.clientKey(r), signupMaxPerIP); !ok {
		tooMany(w, wait)
		return acc, "", false
	}
	if ok, wait := st.signupTel.take("p:"+phone, signupMaxPerPhone); !ok {
		tooMany(w, wait)
		return acc, "", false
	}
	ctx := r.Context()
	if _, err := as.FindAccountByPhone(ctx, phone); err == nil {
		authErr(w, http.StatusConflict, "phone_taken")
		return acc, "", false
	} else if !errors.Is(err, db.ErrAccountNotFound) {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return acc, "", false
	}
	hash, err, hok := a.hashPW(w, password)
	if !hok {
		return acc, "", false
	}
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return acc, "", false
	}
	shopID, err = a.License.CreateTrialShop(ip)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return acc, "", false
	}
	acc, err = ss.CreateAccountWithShop(ctx, phone, hash, shopID, storeName)
	if err != nil {
		a.License.DiscardTrialShop(shopID) // compensate: no orphan trial without an account
		if errors.Is(err, db.ErrPhoneTaken) {
			authErr(w, http.StatusConflict, "phone_taken")
			return acc, "", false
		}
		authErr(w, http.StatusInternalServerError, "internal_error")
		return acc, "", false
	}
	return acc, shopID, true
}

// handleAuthSignup creates an account plus a brand-new server-minted trial shop in one go.
func (a *API) handleAuthSignup(w http.ResponseWriter, r *http.Request) {
	as, ss, ok := a.signupStores(w)
	if !ok {
		return
	}
	c, phone, ok := readCredentials(w, r)
	if !ok {
		return
	}
	storeName, ok := validSignupFields(w, c)
	if !ok {
		return
	}
	dev, derr := parseDevice(c.DeviceID, c.DeviceName, c.Kind)
	if derr != nil {
		authErr(w, http.StatusBadRequest, "invalid_device_id")
		return
	}
	acc, shopID, ok := a.createSignup(w, r, as, ss, phone, c.Password, storeName)
	if !ok {
		return
	}
	tok, err := a.mintToken(r.Context(), shopID, dev, "signup", maskIP(a.clientIP(r)))
	if err != nil {
		writeMintError(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"phone": acc.Phone, "shops": []loginShop{
		{ShopID: shopID, StoreName: storeName, SyncURL: a.PublicBaseURL, SyncToken: tok},
	}})
}

// handleLinkOffer (auth: shop Bearer token) creates a single-use 45 s code for the caller's shop.
func (a *API) handleLinkOffer(w http.ResponseWriter, r *http.Request) {
	shop := db.ShopFrom(r.Context())
	if shop == "" || shop == db.DefaultShop { // no shop never stands in for one
		authErr(w, http.StatusBadRequest, "shop_not_supported")
		return
	}
	if strings.TrimSpace(r.Header.Get("X-Device-ID")) == "" {
		authErr(w, http.StatusBadRequest, "device_id_required")
		return
	}
	// Linking a NEW phone is a cloud feature: a suspended subscription answers 402 subscription_required. Devices
	// already linked keep working, and the kassa keeps selling and syncing.
	if !a.requireCloud(w, r) {
		return
	}
	code, err := a.signup().codes.offer(shop)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	qr := "baribiz://link?c=" + code + "&u=" + url.QueryEscape(a.PublicBaseURL)
	writeJSON(w, http.StatusOK, map[string]any{"code": code, "qr": qr, "expires_in": int(linkTTL.Seconds())})
}

// handleLinkClaim (public) exchanges a live code for the shop's sync credentials.
func (a *API) handleLinkClaim(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Code       string `json:"code"`
		DeviceID   string `json:"device_id"`
		DeviceName string `json:"device_name"`
		Kind       string `json:"kind"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	if a.License == nil {
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
		return
	}
	dev, derr := parseDevice(body.DeviceID, body.DeviceName, body.Kind)
	if derr != nil {
		authErr(w, http.StatusBadRequest, "invalid_device_id")
		return
	}
	st := a.signup()
	ip := a.clientKey(r)
	if ok, wait := st.claimMin.take("i:"+ip, claimMaxPerMinute); !ok {
		tooMany(w, wait)
		return
	}
	if ok, wait := st.claimHour.take("i:"+ip, claimMaxPerHour); !ok {
		tooMany(w, wait)
		return
	}
	invalid := func() { authErr(w, http.StatusNotFound, "invalid_or_expired") }
	norm := normalizeLinkCode(body.Code)
	if len(norm) != linkCodeLen {
		invalid()
		return
	}
	shop, ok := st.codes.consume(norm)
	if !ok || a.License.CheckShop(shop) != nil {
		invalid()
		return
	}
	tok, err := a.mintToken(r.Context(), shop, dev, "claim", maskIP(a.clientIP(r)))
	if err != nil {
		writeMintError(w, err)
		return
	}
	name := ""
	if ss, ok := a.Store.(db.SignupStore); ok {
		if n, err := ss.ShopStoreName(r.Context(), shop); err == nil {
			name = n
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{"shop_id": shop, "store_name": name, "sync_url": a.PublicBaseURL, "sync_token": tok, "expires_in": 0})
}
