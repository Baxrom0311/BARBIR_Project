package handlers

import (
	"bytes"
	"encoding/json"
	"log"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type qrStarted struct {
	RequestID  string `json:"request_id"`
	Code       string `json:"code"`
	PollSecret string `json:"poll_secret"`
	QR         string `json:"qr"`
	Match      string `json:"match"`
	ExpiresIn  int    `json:"expires_in"`
}

func qrStart(t *testing.T, h http.Handler) qrStarted {
	t.Helper()
	rec := post(h, "/api/v1/auth/qr/start", "", map[string]any{"device_name": "Windows POS", "device_id": "dev-abcdef12"})
	var s qrStarted
	_ = json.Unmarshal(rec.Body.Bytes(), &s)
	if rec.Code != 200 || len(s.Code) != 8 || s.PollSecret == "" || s.RequestID == "" || s.ExpiresIn != 45 || s.QR != "baribiz://login?c="+s.Code {
		t.Fatalf("start: %d %s", rec.Code, rec.Body)
	}
	return s
}

func qrStatus(h http.Handler, s qrStarted) *httptest.ResponseRecorder {
	return post(h, "/api/v1/auth/qr/status", "", map[string]any{"request_id": s.RequestID, "poll_secret": s.PollSecret})
}

func qrInfo(h http.Handler, token, code string) *httptest.ResponseRecorder {
	return authedReq(h, http.MethodGet, "/api/v1/auth/qr/info?code="+code, token, nil)
}

func qrApprove(h http.Handler, token string, s qrStarted, approve bool) *httptest.ResponseRecorder {
	return qrApproveMatch(h, token, s.Code, s.Match, approve)
}

func qrApproveMatch(h http.Handler, token, code, match string, approve bool) *httptest.ResponseRecorder {
	raw, _ := json.Marshal(map[string]any{"code": code, "approve": approve, "match": match})
	return authedReq(h, http.MethodPost, "/api/v1/auth/qr/approve", token, raw)
}

func TestQRLoginHappyPath(t *testing.T) {
	_, h := authAPI(t)
	tok, shop := newTrialToken(t, h, "1")
	post(h, "/api/v1/auth/register", tok, map[string]any{"phone": "+998901234567", "password": "secret-pass", "store_name": "Magazin 1"})
	s := qrStart(t, h)

	if rec := qrStatus(h, s); rec.Code != 200 || !strings.Contains(rec.Body.String(), `"pending"`) {
		t.Fatalf("pending: %d %s", rec.Code, rec.Body)
	}
	rec := qrInfo(h, tok, strings.ToLower(s.Code))
	var info struct {
		DeviceName string `json:"device_name"`
		Tail       string `json:"device_id_tail"`
		IP         string `json:"ip"`
		Ago        int    `json:"requested_seconds_ago"`
		ExpiresIn  int    `json:"expires_in"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &info)
	if rec.Code != 200 || info.DeviceName != "Windows POS" || info.Tail != "ef12" || info.IP != "5.5.x.x" || info.ExpiresIn < 40 || info.ExpiresIn > 45 {
		t.Fatalf("info: %d %s", rec.Code, rec.Body)
	}
	if rec := qrApprove(h, tok, s, true); rec.Code != 200 || !strings.Contains(rec.Body.String(), `"ok":true`) {
		t.Fatalf("approve: %d %s", rec.Code, rec.Body)
	}
	rec = qrStatus(h, s)
	var got map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &got)
	if rec.Code != 200 || got["state"] != "approved" || got["shop_id"] != shop || got["store_name"] != "Magazin 1" ||
		got["sync_url"] != "https://sync.example" || got["sync_token"] != tok {
		t.Fatalf("approved: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", got["sync_token"].(string), nil); rec.Code != 200 {
		t.Fatalf("delivered token rejected: %d", rec.Code)
	}
	if rec := qrStatus(h, s); rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("second status: %d %s", rec.Code, rec.Body)
	}
	if rec := qrApprove(h, tok, s, true); rec.Code != 404 {
		t.Fatalf("approve after delivery: %d", rec.Code)
	}
}

func TestQRLoginDenyAndDoubleDecision(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	s := qrStart(t, h)
	if rec := qrApprove(h, tok, s, false); rec.Code != 200 {
		t.Fatalf("deny: %d %s", rec.Code, rec.Body)
	}
	if rec := qrApprove(h, tok, s, true); rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("approve after deny: %d %s", rec.Code, rec.Body)
	}
	if rec := qrInfo(h, tok, s.Code); rec.Code != 404 {
		t.Fatalf("info after decision: %d", rec.Code)
	}
	rec := qrStatus(h, s)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"denied"`) || strings.Contains(rec.Body.String(), "sync_token") {
		t.Fatalf("denied: %d %s", rec.Code, rec.Body)
	}
	if rec := qrStatus(h, s); rec.Code != 404 {
		t.Fatalf("denied twice: %d", rec.Code)
	}
}

func TestQRLoginWrongSecretAndID(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	s := qrStart(t, h)
	qrApprove(h, tok, s, true)
	bad := s
	bad.PollSecret = "nope"
	if rec := qrStatus(h, bad); rec.Code != 404 {
		t.Fatalf("wrong secret: %d", rec.Code)
	}
	bad = s
	bad.RequestID = "nope"
	if rec := qrStatus(h, bad); rec.Code != 404 {
		t.Fatalf("wrong id: %d", rec.Code)
	}
	// the wrong attempts did not consume the credentials
	if rec := qrStatus(h, s); rec.Code != 200 || !strings.Contains(rec.Body.String(), "approved") {
		t.Fatalf("legit poll after bad ones: %d %s", rec.Code, rec.Body)
	}
}

func TestQRLoginExpiry(t *testing.T) {
	a, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	now := time.Now()
	var off atomic.Int64
	a.signup().qr.now = func() time.Time { return now.Add(time.Duration(off.Load())) }
	s := qrStart(t, h)
	off.Store(int64(46 * time.Second))
	if rec := qrInfo(h, tok, s.Code); rec.Code != 404 {
		t.Fatalf("info expired: %d", rec.Code)
	}
	if rec := qrApprove(h, tok, s, true); rec.Code != 404 {
		t.Fatalf("approve expired: %d", rec.Code)
	}
	if rec := qrStatus(h, s); rec.Code != 404 {
		t.Fatalf("status expired: %d", rec.Code)
	}
}

func TestQRLoginAuthRequired(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	s := qrStart(t, h)
	if rec := qrInfo(h, "", s.Code); rec.Code != 401 {
		t.Fatalf("info unauth: %d", rec.Code)
	}
	if rec := qrApprove(h, "bogus", s, true); rec.Code != 401 {
		t.Fatalf("approve unauth: %d", rec.Code)
	}
	if rec := qrApprove(h, "x-sync-token-0123456789", s, true); rec.Code != 400 || errCode(rec) != "shop_not_supported" {
		t.Fatalf("legacy shop: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/qr/approve", tok, []byte(`{"code":"`+s.Code+`"}`)); rec.Code != 400 {
		t.Fatalf("missing approve flag: %d", rec.Code)
	}
	if rec := qrInfo(h, tok, "ZZZZ2222"); rec.Code != 404 {
		t.Fatalf("unknown code: %d", rec.Code)
	}
}

func TestQRStartValidation(t *testing.T) {
	_, h := authAPI(t)
	for name, b := range map[string]map[string]any{
		"no name":     {"device_name": "  ", "device_id": "dev-abcdef12"},
		"long name":   {"device_name": strings.Repeat("a", 61), "device_id": "dev-abcdef12"},
		"short id":    {"device_name": "POS", "device_id": "abc"},
		"long id":     {"device_name": "POS", "device_id": strings.Repeat("a", 65)},
		"only ctrl":   {"device_name": "\x01\x02", "device_id": "dev-abcdef12"},
		"missing all": {},
	} {
		if rec := post(h, "/api/v1/auth/qr/start", "", b); rec.Code != 400 {
			t.Errorf("%s: %d %s", name, rec.Code, rec.Body)
		}
	}
	// sanitized, not rejected
	rec := post(h, "/api/v1/auth/qr/start", "", map[string]any{"device_name": "  Win\x00dows\n  POS ", "device_id": "dev-abcdef12"})
	if rec.Code != 200 {
		t.Fatalf("sanitize: %d %s", rec.Code, rec.Body)
	}
}

func TestQRRateLimits(t *testing.T) {
	_, h := authAPI(t)
	for i := 0; i < 10; i++ {
		qrStart(t, h)
	}
	rec := post(h, "/api/v1/auth/qr/start", "", map[string]any{"device_name": "POS", "device_id": "dev-abcdef12"})
	if rec.Code != 429 || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("start limit: %d", rec.Code)
	}
	a, h := authAPI(t)
	st := a.signup()
	for i := 0; i < 120; i++ {
		st.qrPoll.take("i:5.5.5.5", 120)
	}
	if rec := post(h, "/api/v1/auth/qr/status", "", map[string]any{"request_id": "a", "poll_secret": "b"}); rec.Code != 429 {
		t.Fatalf("poll limit: %d", rec.Code)
	}
	tok, _ := newTrialToken(t, h, "1")
	for i := 0; i < 30; i++ {
		st.qrPhone.take("s:"+shopOf(t, a, tok), 30)
	}
	if rec := qrInfo(h, tok, "ZZZZ2222"); rec.Code != 429 {
		t.Fatalf("phone limit: %d", rec.Code)
	}
}

func shopOf(t *testing.T, a *API, token string) string {
	t.Helper()
	shop, ok := a.authenticate(token)
	if !ok {
		t.Fatal("token does not authenticate")
	}
	return shop
}

func TestQRConcurrentApprove(t *testing.T) {
	_, h := authAPI(t)
	tokA, _ := newTrialToken(t, h, "1")
	tokB, _ := newTrialToken(t, h, "2")
	s := qrStart(t, h)
	var wins atomic.Int32
	var wg sync.WaitGroup
	for i := 0; i < 8; i++ {
		tok := tokA
		if i%2 == 1 {
			tok = tokB
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			if qrApprove(h, tok, s, true).Code == 200 {
				wins.Add(1)
			}
		}()
	}
	wg.Wait()
	if wins.Load() != 1 {
		t.Fatalf("%d winners, want 1", wins.Load())
	}
}

func TestQRSecretsNeverLogged(t *testing.T) {
	var buf bytes.Buffer
	log.SetOutput(&buf)
	defer log.SetOutput(os.Stderr)
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	s := qrStart(t, h)
	qrInfo(h, tok, s.Code)
	qrApprove(h, tok, s, true)
	qrStatus(h, s)
	for _, secret := range []string{s.Code, s.PollSecret, s.RequestID, tok} {
		if strings.Contains(buf.String(), secret) {
			t.Fatalf("secret leaked into log output: %q", buf.String())
		}
	}
}
