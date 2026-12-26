package handlers

import (
	"net"
	"net/http"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
)

const (
	// authMaxPerPhoneIP bounds guesses of one phone from one client; authMaxPerPhone is the looser phone-only cap:
	// a stranger cannot lock a phone out with a single address, yet distributed guessing stays bounded.
	authMaxPerPhoneIP = 5
	authMaxPerPhone   = 30
	authMaxPerIP      = 20

	hashConcurrency = 4 // simultaneous argon2 operations (each takes tens of MB and tens of ms)
	hashWaitDefault = time.Second
)

// limiterIP is the rate-limit identity of a client address: IPv4 as is, IPv6 reduced to its /64 (a single
// subscriber owns a whole /64, so per-address limits would be trivially bypassed).
func limiterIP(s string) string {
	ip := net.ParseIP(s)
	if ip == nil {
		return s
	}
	if v4 := ip.To4(); v4 != nil {
		return v4.String()
	}
	return ip.Mask(net.CIDRMask(64, 128)).String() + "/64"
}

// clientKey is the limiter key of a request's client (see limiterIP).
func (a *API) clientKey(r *http.Request) string { return limiterIP(a.clientIP(r)) }

// authAttempt is a set of reserved failure slots of one password-checked request.
type authAttempt struct {
	f     *failLimiter
	pi    string
	phone string
	ip    string
}

// beginAuth reserves one attempt on (phone, ip), phone and ip BEFORE the password is checked. When any limit is
// reached it answers 429 and returns false. The caller must call success() or abort() (or leave the
// reservation standing, which is what a wrong password does).
func (a *API) beginAuth(w http.ResponseWriter, phone string, r *http.Request) (*authAttempt, bool) {
	f := a.failures()
	ik := a.clientKey(r)
	t := &authAttempt{f: f, pi: "pi:" + phone + "|" + ik, phone: "p:" + phone, ip: "i:" + ik}
	var taken []string
	for _, k := range []struct {
		key   string
		limit int
	}{{t.pi, authMaxPerPhoneIP}, {t.phone, authMaxPerPhone}, {t.ip, authMaxPerIP}} {
		if ok, wait := f.reserve(k.key, k.limit); !ok {
			for _, done := range taken {
				f.refund(done)
			}
			tooMany(w, wait)
			return nil, false
		}
		taken = append(taken, k.key)
	}
	return t, true
}

// success clears the (phone, ip) failures and gives the shared counters their slots back.
func (t *authAttempt) success() {
	t.f.reset(t.pi)
	t.f.refund(t.phone)
	t.f.refund(t.ip)
}

// abort refunds everything (server-side failure that says nothing about the caller's credentials).
func (t *authAttempt) abort() {
	t.f.refund(t.pi)
	t.f.refund(t.phone)
	t.f.refund(t.ip)
}

func (a *API) hashSlots() chan struct{} {
	a.hashInit.Do(func() { a.hashSem = make(chan struct{}, hashConcurrency) })
	return a.hashSem
}

// acquireHash takes one of the argon2 slots, waiting at most hashWait. On saturation it answers
// 503 {"error":"busy"} with Retry-After: 2 and returns false.
func (a *API) acquireHash(w http.ResponseWriter) bool {
	sem := a.hashSlots()
	wait := a.hashWait
	if wait <= 0 {
		wait = hashWaitDefault
	}
	t := time.NewTimer(wait)
	defer t.Stop()
	select {
	case sem <- struct{}{}:
		return true
	case <-t.C:
		w.Header().Set("Retry-After", "2")
		authErr(w, http.StatusServiceUnavailable, "busy")
		return false
	}
}

func (a *API) releaseHash() { <-a.hashSlots() }

// verifyPW checks a password under the argon2 semaphore. ok=false means 503 was written.
func (a *API) verifyPW(w http.ResponseWriter, password, hash string) (match, ok bool) {
	if !a.acquireHash(w) {
		return false, false
	}
	defer a.releaseHash()
	if a.verifyHook != nil {
		return a.verifyHook(password, hash), true
	}
	return accounts.VerifyPassword(password, hash), true
}

// hashPW hashes a password under the argon2 semaphore. ok=false means 503 was written.
func (a *API) hashPW(w http.ResponseWriter, password string) (hash string, err error, ok bool) {
	if !a.acquireHash(w) {
		return "", nil, false
	}
	defer a.releaseHash()
	h, err := accounts.HashPassword(password)
	return h, err, true
}

var (
	dummyHashOnce sync.Once
	dummyHash     string
)

// burnPW spends the same argon2 time as a real verification (unknown-phone timing equalizer).
func (a *API) burnPW(w http.ResponseWriter, password string) bool {
	dummyHashOnce.Do(func() { dummyHash, _ = accounts.HashPassword("baribiz-dummy-password") })
	_, ok := a.verifyPW(w, password, dummyHash)
	return ok
}
