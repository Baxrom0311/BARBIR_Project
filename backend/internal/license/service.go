package license

import (
	"crypto/rand"
	"crypto/subtle"
	"encoding/hex"
	"errors"
	"fmt"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"
)

var hexSHA256 = regexp.MustCompile(`^[0-9a-f]{64}$`)

// Alert is invoked for suspicious events (trial farming, device limit hits). It must not block.
type Alert func(msg string)

type Service struct {
	mu     sync.Mutex
	fs     *fileStore
	signer *Signer
	now    func() time.Time
	alert  Alert

	// Alerts are queued while the registry locks are held and delivered from a goroutine after they are
	// released, so a slow/unreachable Telegram can never stall licensing.
	pmu     sync.Mutex
	pending []string
	wg      sync.WaitGroup
	dmu     sync.Mutex // serializes deliveries so the Alert sink is never called concurrently

	// mirrorDebounce overrides the Postgres mirror's coalescing delay (tests); zero means the default.
	mirrorDebounce time.Duration
}

// NewService opens the registry at path ("" = in memory). signer may be nil: public endpoints then
// report ErrNotConfigured instead of silently handing out unsigned/forgeable state.
func NewService(path string, signer *Signer, alert Alert) (*Service, error) {
	fs, err := openFileStore(path)
	if err != nil {
		return nil, err
	}
	return &Service{fs: fs, signer: signer, now: time.Now, alert: alert}, nil
}

func (s *Service) SetClock(now func() time.Time) { s.now = now }

// notify queues an alert; it never calls out while locks are held. Every public method that may notify
// defers s.flush() BEFORE taking its locks, so delivery happens after they are released.
func (s *Service) notify(format string, args ...any) {
	if s.alert == nil {
		return
	}
	s.pmu.Lock()
	s.pending = append(s.pending, fmt.Sprintf(format, args...))
	s.pmu.Unlock()
}

// flush delivers queued alerts asynchronously (in order, from one goroutine).
func (s *Service) flush() {
	s.pmu.Lock()
	msgs := s.pending
	s.pending = nil
	s.pmu.Unlock()
	if len(msgs) == 0 || s.alert == nil {
		return
	}
	s.wg.Add(1)
	go func() {
		defer s.wg.Done()
		s.dmu.Lock()
		defer s.dmu.Unlock()
		for _, m := range msgs {
			s.alert(m)
		}
	}()
}

// wait blocks until in-flight alert deliveries finish (tests / graceful shutdown).
func (s *Service) wait() { s.wg.Wait() }

// CleanFingerprint validates and normalizes a client fingerprint.
func CleanFingerprint(in Fingerprint) (Fingerprint, error) {
	out := Fingerprint{}
	for _, field := range FingerprintFields {
		v := strings.ToLower(strings.TrimSpace(in[field]))
		if v == "" {
			continue
		}
		if !hexSHA256.MatchString(v) {
			return nil, ErrInvalidFingerprint
		}
		out[field] = v
	}
	if len(out) < MinFingerprintParts {
		return nil, ErrInvalidFingerprint
	}
	return out, nil
}

// Matches reports whether two fingerprints describe the same machine: at least two identical
// components (so replacing one disk/NIC does not lose the trial), or all of them when fewer exist.
func Matches(a, b Fingerprint) bool {
	same, common := 0, 0
	for k, av := range a {
		if bv, ok := b[k]; ok {
			common++
			if av == bv {
				same++
			}
		}
	}
	if same >= MinFingerprintParts {
		return true
	}
	return common > 0 && common < MinFingerprintParts && same == common
}

// fingerprintsEqual reports whether two fingerprints have exactly the same keys and values.
func fingerprintsEqual(a, b Fingerprint) bool {
	if len(a) != len(b) {
		return false
	}
	for k, v := range a {
		if bv, ok := b[k]; !ok || bv != v {
			return false
		}
	}
	return true
}

func merge(dst, src Fingerprint) Fingerprint {
	if dst == nil {
		dst = Fingerprint{}
	}
	for k, v := range src {
		dst[k] = v
	}
	return dst
}

func (s *Service) requireSigner() error {
	if s.signer == nil {
		return ErrNotConfigured
	}
	return nil
}

func daysLeft(now, end time.Time) int {
	if !end.After(now) {
		return 0
	}
	return int((end.Sub(now) + 24*time.Hour - 1) / (24 * time.Hour))
}

// StartTrial registers (or looks up) the 15-day trial for this machine. The start date is server-owned:
// calling it again after a reinstall returns the ORIGINAL clock, never a new one.
func (s *Service) StartTrial(ip, deviceID string, fp Fingerprint) (Result, error) {
	if err := s.requireSigner(); err != nil {
		return Result{}, err
	}
	clean, err := CleanFingerprint(fp)
	if err != nil {
		return Result{}, err
	}
	defer s.flush()
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	now := s.now()
	st := &s.fs.st

	var trial *Trial
	for i := range st.Trials {
		if Matches(st.Trials[i].Fingerprint, clean) {
			trial = &st.Trials[i]
			break
		}
	}
	// exact: this request proves the stored fingerprint (same keys, same values) or created the trial.
	// A fuzzy match (2+ shared components) is good enough to keep the trial CLOCK honest, but NOT to hand out
	// the trial's shop identity: anyone who knows two hashed components could otherwise take over the shop.
	exact := true
	if trial == nil {
		recent := 0
		for _, t := range st.Trials {
			if t.IP == ip && now.Sub(t.StartedAt) < TrialIPWindow {
				recent++
			}
		}
		if recent >= MaxTrialsPerIP {
			s.notify("⚠️ Sinov limiti: IP %s dan %d-chi yangi sinov so'rovi rad etildi", ip, recent+1)
			return Result{}, ErrTrialLimit
		}
		st.Trials = append(st.Trials, Trial{
			ID:          newID(),
			Fingerprint: clean,
			StartedAt:   now,
			EndsAt:      now.Add(TrialDays * 24 * time.Hour),
			IP:          ip,
		})
		trial = &st.Trials[len(st.Trials)-1]
		s.notify("🆕 Yangi sinov boshlandi (IP %s), %d kun", ip, TrialDays)
	} else if fingerprintsEqual(trial.Fingerprint, clean) {
		// nothing new to learn
	} else {
		// Fuzzy match: do NOT merge the caller's components into the stored fingerprint, otherwise a few
		// requests would let an attacker rewrite it until it equals theirs and then pass the exact check.
		exact = false
	}
	trial.LastSeen = now
	if deviceID != "" && !contains(trial.DeviceIDs, deviceID) {
		trial.DeviceIDs = append(trial.DeviceIDs, deviceID)
		if len(trial.DeviceIDs) > 3 {
			trial.DeviceIDs = trial.DeviceIDs[len(trial.DeviceIDs)-3:]
		}
	}
	if err := s.fs.save(); err != nil {
		return Result{}, err
	}
	if trial.Blocked {
		return Result{}, ErrBlocked
	}
	res := Result{ServerTime: now.Unix(), ValidUntil: trial.EndsAt.Unix(), DaysLeft: daysLeft(now, trial.EndsAt)}
	if !now.Before(trial.EndsAt) {
		res.Status = "trial_expired"
		if exact {
			res.ShopID = "trial-" + trial.ID
		}
		return res, nil
	}
	res.Status = "trial"
	claims := Claims{
		Version:     TokenVersion,
		Kind:        "trial",
		DeviceID:    deviceID,
		Fingerprint: clean,
		IssuedAt:    now.Unix(),
		ValidUntil:  trial.EndsAt.Unix(),
		RefreshBy:   trial.EndsAt.Unix(),
		GraceUntil:  trial.EndsAt.Unix(),
	}
	if exact {
		claims.TrialID = trial.ID
		claims.ShopID = "trial-" + trial.ID
		claims.Fingerprint = trial.Fingerprint
	}
	tok, err := s.signer.Sign(claims)
	if err != nil {
		return Result{}, err
	}
	res.Token = tok
	// A fuzzy match gets the trial status and a token bound to its own fingerprint, but no shop identity:
	// withShop yields an empty shop_id and sync_token because the claims carry no trial id.
	return s.withShop(res, claims, exact), nil
}

// Activate binds a paid license key to this machine. allowNew=false is used by refresh (never adds a device).
func (s *Service) Activate(key, ip, deviceID string, fp Fingerprint, allowNew bool) (Result, error) {
	if err := s.requireSigner(); err != nil {
		return Result{}, err
	}
	clean, err := CleanFingerprint(fp)
	if err != nil {
		return Result{}, err
	}
	key = NormalizeKey(key)
	defer s.flush()
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	now := s.now()
	st := &s.fs.st

	var lic *License
	for i := range st.Licenses {
		if st.Licenses[i].Key == key {
			lic = &st.Licenses[i]
			break
		}
	}
	if lic == nil {
		return Result{}, ErrInvalidKey
	}
	if lic.Status != "active" {
		return Result{}, ErrRevoked
	}
	if !lic.ValidUntil.IsZero() && !now.Before(lic.ValidUntil) {
		return Result{}, ErrExpired
	}

	idx := -1
	for i := range lic.Activations {
		if Matches(lic.Activations[i].Fingerprint, clean) {
			idx = i
			break
		}
	}
	if idx < 0 {
		if !allowNew {
			return Result{}, ErrNotActivated
		}
		if len(lic.Activations) >= lic.MaxDevices {
			s.notify("⚠️ Litsenziya %s (%s): qurilma limiti (%d) oshdi, IP %s", lic.Key, lic.Customer, lic.MaxDevices, ip)
			return Result{}, ErrDeviceLimit
		}
		lic.Activations = append(lic.Activations, Activation{
			DeviceID: deviceID, Fingerprint: clean, IP: ip, ActivatedAt: now,
		})
		idx = len(lic.Activations) - 1
		if lic.ValidUntil.IsZero() {
			lic.ValidUntil = now.Add(time.Duration(lic.DurationDays) * 24 * time.Hour)
		}
		s.notify("✅ Litsenziya %s (%s) yangi qurilmada faollashtirildi (%d/%d), amal qiladi: %s",
			lic.Key, lic.Customer, len(lic.Activations), lic.MaxDevices, lic.ValidUntil.Format("2006-01-02"))
	}
	act := &lic.Activations[idx]
	act.Fingerprint = merge(act.Fingerprint, clean)
	act.DeviceID = deviceID
	act.LastSeen = now
	if err := s.fs.save(); err != nil {
		return Result{}, err
	}

	refreshBy := now.Add(RefreshWindow)
	graceUntil := refreshBy.Add(GracePeriod)
	if refreshBy.After(lic.ValidUntil) {
		refreshBy = lic.ValidUntil
	}
	if graceUntil.After(lic.ValidUntil) {
		graceUntil = lic.ValidUntil
	}
	claims := Claims{
		Version:     TokenVersion,
		Kind:        "license",
		Key:         lic.Key,
		ShopID:      LicenseShopID(s.signer.ShopTokenKey(), lic.Key),
		Customer:    lic.Customer,
		DeviceID:    deviceID,
		Fingerprint: act.Fingerprint,
		IssuedAt:    now.Unix(),
		ValidUntil:  lic.ValidUntil.Unix(),
		RefreshBy:   refreshBy.Unix(),
		GraceUntil:  graceUntil.Unix(),
		Profile:     lic.Profile,
	}
	tok, err := s.signer.Sign(claims)
	if err != nil {
		return Result{}, err
	}
	return s.withShop(Result{
		Status: "licensed", Token: tok, ServerTime: now.Unix(),
		ValidUntil: lic.ValidUntil.Unix(), DaysLeft: daysLeft(now, lic.ValidUntil), Customer: lic.Customer,
	}, claims, true), nil
}

// ---- admin operations ----

func (s *Service) CreateLicense(customer string, days, maxDevices int) (License, error) {
	if days <= 0 || days > 3660 {
		return License{}, fmt.Errorf("days must be 1..3660")
	}
	if maxDevices <= 0 {
		maxDevices = 1
	}
	if maxDevices > 20 {
		return License{}, fmt.Errorf("max_devices must be <= 20")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	lic := License{
		Key:          newKey(),
		Customer:     strings.TrimSpace(customer),
		DurationDays: days,
		MaxDevices:   maxDevices,
		Status:       "active",
		CreatedAt:    s.now(),
	}
	s.fs.st.Licenses = append(s.fs.st.Licenses, lic)
	if err := s.fs.save(); err != nil {
		return License{}, err
	}
	return lic, nil
}

func (s *Service) ListLicenses() []License {
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	out := make([]License, len(s.fs.st.Licenses))
	for i, l := range s.fs.st.Licenses {
		out[i] = l.clone()
	}
	sort.Slice(out, func(i, j int) bool { return out[i].CreatedAt.After(out[j].CreatedAt) })
	return out
}

func (s *Service) Revoke(key string) error {
	return s.mutateLicense(key, func(l *License) error { l.Status = "revoked"; return nil })
}

// Extend adds days to a license (starting from now if it already ran out).
func (s *Service) Extend(key string, days int) error {
	if days <= 0 || days > 3660 {
		return fmt.Errorf("days must be 1..3660")
	}
	return s.mutateLicense(key, func(l *License) error {
		// A revoked license must stay revoked: extending it must not silently bring it back to life.
		if l.Status != "active" {
			return ErrRevoked
		}
		if l.ValidUntil.IsZero() {
			l.DurationDays += days
			return nil
		}
		base := l.ValidUntil
		if n := s.now(); base.Before(n) {
			base = n
		}
		l.ValidUntil = base.Add(time.Duration(days) * 24 * time.Hour)
		return nil
	})
}

// SetProfile stores the per-shop profile; the POS receives it with its next token refresh.
func (s *Service) SetProfile(key string, p Profile) error {
	if err := p.Validate(); err != nil {
		return err
	}
	return s.mutateLicense(key, func(l *License) error { l.Profile = &p; return nil })
}

// ReleaseDevices frees all device slots (customer replaced the PC).
func (s *Service) ReleaseDevices(key string) error {
	return s.mutateLicense(key, func(l *License) error { l.Activations = nil; return nil })
}

func (s *Service) mutateLicense(key string, fn func(*License) error) error {
	key = NormalizeKey(key)
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	for i := range s.fs.st.Licenses {
		if s.fs.st.Licenses[i].Key == key {
			if err := fn(&s.fs.st.Licenses[i]); err != nil {
				return err
			}
			return s.fs.save()
		}
	}
	return ErrInvalidKey
}

// ---- helpers ----

const keyAlphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789" // no 0/O/1/I

func newKey() string {
	buf := make([]byte, 16)
	_, _ = rand.Read(buf)
	var sb strings.Builder
	sb.WriteString("BARI")
	for i, b := range buf {
		if i%4 == 0 {
			sb.WriteByte('-')
		}
		sb.WriteByte(keyAlphabet[int(b)%len(keyAlphabet)])
	}
	return sb.String()
}

// NormalizeKey makes user input forgiving (case, spaces, missing dashes).
func NormalizeKey(k string) string {
	k = strings.ToUpper(strings.TrimSpace(k))
	k = strings.ReplaceAll(strings.ReplaceAll(k, " ", ""), "-", "")
	if len(k) != 20 || !strings.HasPrefix(k, "BARI") {
		return k
	}
	return fmt.Sprintf("BARI-%s-%s-%s-%s", k[4:8], k[8:12], k[12:16], k[16:20])
}

func newID() string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func contains(list []string, v string) bool {
	for _, x := range list {
		if x == v {
			return true
		}
	}
	return false
}

// VerifyClientToken checks a POS-supplied license token for a cloud request: our own signature, the
// device it was issued to (id and hardware fingerprint), its offline window, block state and (for paid licenses) that the key is still
// active. deviceID is mandatory: an empty id fails when the token is device-bound, so omitting the
// header cannot dodge the binding. This is what makes a cracked .exe lose cloud sync, Telegram alerts and
// backups.
//
// The fingerprint uses the same Matches rule as the POS itself. It only stops accidental or casual token
// reuse: the token payload is readable and lists the very hashes a client would have to send.
func (s *Service) VerifyClientToken(token, deviceID string, fp Fingerprint) error {
	_, err := s.ClientClaims(token, deviceID, fp)
	return err
}

// ClientClaims is VerifyClientToken that also returns the verified claims.
func (s *Service) ClientClaims(token, deviceID string, fp Fingerprint) (Claims, error) {
	return s.verifyToken(token, deviceID, fp, true)
}

// VerifyShopToken validates the shop's token as presented by the phone companion app: signature, expiry,
// revocation and block state all apply, but the desktop device binding does not (the phone cannot carry the
// POS's device id).
func (s *Service) VerifyShopToken(token string) error {
	_, err := s.ShopClaims(token)
	return err
}

// ShopClaims is VerifyShopToken that also returns the verified claims.
func (s *Service) ShopClaims(token string) (Claims, error) {
	return s.verifyToken(token, "", nil, false)
}

// CheckShop reports the licensing state of a shop id as seen by the registry: ErrRevoked / ErrExpired /
// ErrBlocked, or ErrInvalidKey when no trial or license maps to it. This is what makes revocation reach the
// stateless per-shop sync tokens. Licensed shop ids are opaque HMAC digests, so the licenses are iterated and
// compared (the registry is small).
func (s *Service) CheckShop(shopID string) error {
	if s == nil || s.signer == nil {
		return ErrNotConfigured
	}
	now := s.now()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	switch {
	case strings.HasPrefix(shopID, "trial-"):
		id := strings.TrimPrefix(shopID, "trial-")
		for i := range s.fs.st.Trials {
			t := &s.fs.st.Trials[i]
			if t.ID != id {
				continue
			}
			if t.Blocked {
				return ErrBlocked
			}
			if !now.Before(t.EndsAt) {
				return ErrExpired
			}
			return nil
		}
	case strings.HasPrefix(shopID, "lic-"):
		k := s.signer.ShopTokenKey()
		for i := range s.fs.st.Licenses {
			l := &s.fs.st.Licenses[i]
			if subtle.ConstantTimeCompare([]byte(LicenseShopID(k, l.Key)), []byte(shopID)) != 1 {
				continue
			}
			if l.Status != "active" {
				return ErrRevoked
			}
			if !l.ValidUntil.IsZero() && !now.Before(l.ValidUntil) {
				return ErrExpired
			}
			return nil
		}
	}
	return ErrInvalidKey
}

func (s *Service) verifyToken(token, deviceID string, fp Fingerprint, bind bool) (Claims, error) {
	if s.signer == nil {
		return Claims{}, ErrNotConfigured
	}
	c, err := Verify(s.signer.PublicKey(), token)
	if err != nil {
		return c, ErrInvalidKey
	}
	now := s.now().Unix()
	if bind && c.DeviceID != "" && c.DeviceID != deviceID {
		return c, ErrNotActivated
	}
	if bind && !Matches(c.Fingerprint, fp) {
		return c, ErrNotActivated
	}
	// A block / revocation is reported before expiry: callers that tolerate an expired token (the kassa keeps
	// syncing its sales after the subscription ends, see checkLicenseForSync) must still refuse a blocked or
	// revoked one.
	switch c.Kind {
	case "trial":
		s.fs.mu.Lock()
		defer s.fs.mu.Unlock()
		for i := range s.fs.st.Trials {
			if Matches(s.fs.st.Trials[i].Fingerprint, c.Fingerprint) && s.fs.st.Trials[i].Blocked {
				return c, ErrBlocked
			}
		}
		if now >= c.ValidUntil {
			return c, ErrExpired
		}
		return c, nil
	case "license":
		s.fs.mu.Lock()
		defer s.fs.mu.Unlock()
		for i := range s.fs.st.Licenses {
			if s.fs.st.Licenses[i].Key == c.Key {
				if s.fs.st.Licenses[i].Status != "active" {
					return c, ErrRevoked
				}
				if now >= c.ValidUntil || now >= c.GraceUntil {
					return c, ErrExpired
				}
				return c, nil
			}
		}
		return c, ErrInvalidKey
	}
	return c, ErrInvalidKey
}

// ShopHardRevoked reports whether the registry says a shop was revoked (license) or blocked (trial). It is the
// narrow gate used for every authenticated endpoint: unlike CheckShop it ignores expiry and unknown shops, so
// old clients are never refused for anything but an explicit revocation / block.
func (s *Service) ShopHardRevoked(shopID string) bool {
	if s == nil || s.signer == nil {
		return false
	}
	err := s.CheckShop(shopID)
	return errors.Is(err, ErrRevoked) || errors.Is(err, ErrBlocked)
}
