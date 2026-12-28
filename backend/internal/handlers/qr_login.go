package handlers

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"math/big"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

const (
	qrTTL            = 45 * time.Second
	qrDecisionGrace  = 30 * time.Second // a decided request stays readable this long so the poller can pick it up
	qrMaxPending     = 20000
	qrStartPerMinute = 10
	qrPollPerMinute  = 120
	qrPhonePerMinute = 30
	qrMaxMatchTries  = 3
)

// qrStore holds pending "QR login" requests IN MEMORY (single server instance, like linkCodes). Only SHA-256
// digests of the code, request id and poll secret are kept as keys/values; none of them is ever logged.
// Approved credentials are held in memory only until delivered once (or until the request expires).
type qrStore struct {
	mu     sync.Mutex
	byCode map[[32]byte]*qrReq
	byID   map[[32]byte]*qrReq
	now    func() time.Time
}

type qrReq struct {
	codeKey    [32]byte
	idKey      [32]byte
	secretHash [32]byte
	deviceName string
	deviceID   string
	deviceKind string
	match      string // 2-digit number shown ONLY on the requesting device; the approver must type it
	attempts   int    // wrong matches so far (qrMaxMatchTries destroys the request)
	ip         string // masked
	created    time.Time
	expires    time.Time
	state      string // pending | minting | approved | denied
	creds      map[string]any
}

func newQRStore() *qrStore {
	return &qrStore{byCode: map[[32]byte]*qrReq{}, byID: map[[32]byte]*qrReq{}, now: time.Now}
}

func (s *qrStore) startJanitor() {
	go func() {
		for range time.Tick(30 * time.Second) {
			s.mu.Lock()
			s.purgeLocked()
			s.mu.Unlock()
		}
	}()
}

func (s *qrStore) purgeLocked() {
	now := s.now()
	for k, r := range s.byCode {
		if !now.Before(r.expires) {
			s.dropLocked(k, r)
		}
	}
}

func (s *qrStore) dropLocked(codeKey [32]byte, r *qrReq) {
	delete(s.byCode, codeKey)
	delete(s.byID, r.idKey)
}

func randomB64(n int) (string, error) {
	b := make([]byte, n)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(b), nil
}

// maskIP hides the host part: 202.79.12.5 -> 202.79.x.x, 2001:db8:1:2::3 -> 2001:db8:x:x.
func maskIP(s string) string {
	ip := net.ParseIP(s)
	if ip == nil {
		return "x.x.x.x"
	}
	if v4 := ip.To4(); v4 != nil {
		return strings.Join([]string{strconv.Itoa(int(v4[0])), strconv.Itoa(int(v4[1])), "x", "x"}, ".")
	}
	return strings.Join([]string{hex.EncodeToString(ip[0:2]), hex.EncodeToString(ip[2:4]), "x", "x"}, ":")
}

func cleanText(s string, max int) (string, bool) {
	var b strings.Builder
	for _, r := range s {
		if unicode.IsControl(r) || !unicode.IsPrint(r) {
			continue
		}
		b.WriteRune(r)
	}
	out := strings.Join(strings.Fields(b.String()), " ")
	n := utf8.RuneCountInString(out)
	return out, n >= 1 && n <= max && utf8.ValidString(out)
}

func (a *API) handleQRStart(w http.ResponseWriter, r *http.Request) {
	var body struct {
		DeviceName string `json:"device_name"`
		DeviceID   string `json:"device_id"`
		Kind       string `json:"kind"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	name, ok := cleanText(body.DeviceName, 60)
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_device_name")
		return
	}
	did, ok := cleanText(body.DeviceID, 64)
	if !ok || len(did) < 8 || strings.Contains(did, " ") {
		authErr(w, http.StatusBadRequest, "invalid_device_id")
		return
	}
	st := a.signup()
	ip := a.clientIP(r)
	if ok, wait := st.qrStart.take("i:"+a.clientKey(r), qrStartPerMinute); !ok {
		tooMany(w, wait)
		return
	}
	reqID, err1 := randomB64(16)
	secret, err2 := randomB64(32)
	mn, err3 := rand.Int(rand.Reader, big.NewInt(90))
	if err1 != nil || err2 != nil || err3 != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	s := st.qr
	var code string
	s.mu.Lock()
	s.purgeLocked()
	if len(s.byCode) >= qrMaxPending {
		s.mu.Unlock()
		tooMany(w, time.Minute)
		return
	}
	for try := 0; try < 5 && code == ""; try++ {
		c, err := newLinkCode()
		if err != nil {
			break
		}
		if _, clash := s.byCode[linkKey(c)]; !clash {
			code = c
		}
	}
	if code == "" {
		s.mu.Unlock()
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	now := s.now()
	req := &qrReq{
		codeKey: linkKey(code), idKey: sha256.Sum256([]byte(reqID)), secretHash: sha256.Sum256([]byte(secret)),
		deviceName: name, deviceID: did, deviceKind: kindOf(body.Kind), match: strconv.Itoa(int(mn.Int64()) + 10),
		ip: maskIP(ip), created: now, expires: now.Add(qrTTL), state: "pending",
	}
	s.byCode[req.codeKey] = req
	s.byID[req.idKey] = req
	s.mu.Unlock()
	writeJSON(w, http.StatusOK, map[string]any{
		"request_id": reqID, "code": code, "poll_secret": secret, "match": req.match,
		"qr": "baribiz://login?c=" + code, "expires_in": int(qrTTL.Seconds()),
	})
}

func (a *API) handleQRStatus(w http.ResponseWriter, r *http.Request) {
	var body struct {
		RequestID  string `json:"request_id"`
		PollSecret string `json:"poll_secret"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	st := a.signup()
	if ok, wait := st.qrPoll.take("i:"+a.clientKey(r), qrPollPerMinute); !ok {
		tooMany(w, wait)
		return
	}
	s := st.qr
	idKey := sha256.Sum256([]byte(body.RequestID))
	secret := sha256.Sum256([]byte(body.PollSecret))
	s.mu.Lock()
	req, ok := s.byID[idKey]
	if !ok || !s.now().Before(req.expires) || subtle.ConstantTimeCompare(secret[:], req.secretHash[:]) != 1 {
		if ok && !s.now().Before(req.expires) {
			s.dropLocked(req.codeKey, req)
		}
		s.mu.Unlock()
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return
	}
	state, creds := req.state, req.creds
	if state != "pending" && state != "minting" {
		s.dropLocked(req.codeKey, req) // delivered exactly once
	}
	if state == "minting" {
		state = "pending"
	}
	s.mu.Unlock()
	switch state {
	case "approved":
		out := map[string]any{"state": "approved"}
		for k, v := range creds {
			out[k] = v
		}
		writeJSON(w, http.StatusOK, out)
	default:
		writeJSON(w, http.StatusOK, map[string]any{"state": state})
	}
}

// qrPhoneLimit throttles the logged-in phone endpoints per client IP and per shop.
func (a *API) qrPhoneLimit(w http.ResponseWriter, r *http.Request, shop string) bool {
	st := a.signup()
	for _, k := range []string{"i:" + a.clientKey(r), "s:" + shop} {
		if ok, wait := st.qrPhone.take(k, qrPhonePerMinute); !ok {
			tooMany(w, wait)
			return false
		}
	}
	return true
}

func (a *API) handleQRInfo(w http.ResponseWriter, r *http.Request) {
	shop := db.ShopFrom(r.Context())
	if shop == "" || shop == db.DefaultShop { // no shop never stands in for one
		authErr(w, http.StatusBadRequest, "shop_not_supported")
		return
	}
	if !a.qrPhoneLimit(w, r, shop) {
		return
	}
	norm := normalizeLinkCode(r.URL.Query().Get("code"))
	s := a.signup().qr
	s.mu.Lock()
	req, ok := s.byCode[linkKey(norm)]
	now := s.now()
	if !ok || req.state != "pending" || !now.Before(req.expires) {
		s.mu.Unlock()
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return
	}
	tail := req.deviceID
	if len(tail) > 4 {
		tail = tail[len(tail)-4:]
	}
	out := map[string]any{
		"device_name": req.deviceName, "device_kind": req.deviceKind, "device_id_tail": tail, "ip": req.ip,
		"requested_seconds_ago": int(now.Sub(req.created).Seconds()), "expires_in": int(req.expires.Sub(now).Seconds()),
	}
	s.mu.Unlock()
	writeJSON(w, http.StatusOK, out)
}

// kindOf normalizes the optional device kind.
func kindOf(k string) string {
	switch k = strings.ToLower(strings.TrimSpace(k)); k {
	case "pos", "phone":
		return k
	}
	return "unknown"
}

// matchText reads the "match" field (JSON number or string) as trimmed text.
func matchText(raw json.RawMessage) string {
	return strings.Trim(strings.TrimSpace(string(raw)), `"`)
}

func (a *API) handleQRApprove(w http.ResponseWriter, r *http.Request) {
	shop := db.ShopFrom(r.Context())
	if shop == "" || shop == db.DefaultShop { // no shop never stands in for one
		authErr(w, http.StatusBadRequest, "shop_not_supported")
		return
	}
	var body struct {
		Code    string          `json:"code"`
		Approve *bool           `json:"approve"`
		Match   json.RawMessage `json:"match"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.Approve == nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	if !a.qrPhoneLimit(w, r, shop) {
		return
	}
	s := a.signup().qr
	s.mu.Lock()
	req, ok := s.byCode[linkKey(normalizeLinkCode(body.Code))]
	now := s.now()
	if !ok || req.state != "pending" || !now.Before(req.expires) { // one decision only; checked and set under one lock
		s.mu.Unlock()
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return
	}
	finish := func() {
		if g := now.Add(qrDecisionGrace); g.After(req.expires) {
			req.expires = g
		}
	}
	if !*body.Approve {
		req.state = "denied"
		finish()
		s.mu.Unlock()
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
		return
	}
	// Anti-phishing: the approver must type the number that is shown on the REQUESTING device only.
	got := matchText(body.Match)
	if len(got) != len(req.match) || subtle.ConstantTimeCompare([]byte(got), []byte(req.match)) != 1 {
		req.attempts++
		if req.attempts >= qrMaxMatchTries {
			s.dropLocked(req.codeKey, req)
		}
		s.mu.Unlock()
		authErr(w, http.StatusBadRequest, "match_failed")
		return
	}
	if a.License == nil || a.License.CheckShop(shop) != nil {
		s.mu.Unlock()
		authErr(w, http.StatusForbidden, "shop_unavailable")
		return
	}
	req.state = "minting" // reserved for this approver; polls still see "pending"
	dev := deviceInfo{ID: req.deviceID, Name: req.deviceName, Kind: req.deviceKind}
	reqIP := req.ip
	s.mu.Unlock()

	tok, err := a.mintToken(r.Context(), shop, dev, "qr", reqIP)
	if err != nil {
		s.mu.Lock()
		if req.state == "minting" {
			req.state = "pending"
		}
		s.mu.Unlock()
		writeMintError(w, err)
		return
	}
	name := ""
	if ss, ok := a.Store.(db.SignupStore); ok {
		if n, err := ss.ShopStoreName(r.Context(), shop); err == nil {
			name = n
		}
	}
	s.mu.Lock()
	req.state = "approved"
	req.creds = map[string]any{"shop_id": shop, "store_name": name, "sync_url": a.PublicBaseURL, "sync_token": tok}
	finish()
	s.mu.Unlock()
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "store_name": name})
}
