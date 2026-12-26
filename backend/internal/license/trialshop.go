package license

import (
	"log"
	"strings"
	"time"
)

// signupIPPrefix marks trials minted by the server for an account signup. Such trials carry an EMPTY device
// fingerprint (so they never fuzzy-match a POS trial request) and a "signup:<ip>" origin (so they do not count
// toward the per-IP device-trial quota in StartTrial, which compares the plain IP).
const signupIPPrefix = "signup:"

// CreateTrialShop mints a brand-new trial shop for an account signup and returns its opaque shop id
// ("trial-<random>", never a license key). It has the normal TrialDays length and no device fingerprint, so
// CheckShop accepts it until the trial ends and MintSyncToken can issue its sync token. Abuse control (per IP
// and per phone) is the caller's job; this does not consume the device-trial limit.
func (s *Service) CreateTrialShop(ip string) (string, error) {
	if err := s.requireSigner(); err != nil {
		return "", err
	}
	defer s.flush()
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	now := s.now()
	t := Trial{
		ID:        newID(),
		StartedAt: now,
		EndsAt:    now.Add(TrialDays * 24 * time.Hour),
		IP:        signupIPPrefix + ip,
		LastSeen:  now,
	}
	s.fs.st.Trials = append(s.fs.st.Trials, t)
	if err := s.fs.save(); err != nil {
		s.fs.st.Trials = s.fs.st.Trials[:len(s.fs.st.Trials)-1]
		return "", err
	}
	// Deliberately NO Telegram alert: signups are public and would flood the owner chat (log line only, no PII).
	log.Printf("[signup] new trial shop created (%d days)", TrialDays)
	return "trial-" + t.ID, nil
}

// DiscardTrialShop removes a trial created by CreateTrialShop (compensation when the account transaction
// fails). It refuses anything that is not a fingerprint-less signup trial, so it can never delete a real POS trial.
func (s *Service) DiscardTrialShop(shopID string) {
	if s == nil || !strings.HasPrefix(shopID, "trial-") {
		return
	}
	id := strings.TrimPrefix(shopID, "trial-")
	s.mu.Lock()
	defer s.mu.Unlock()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	tr := s.fs.st.Trials
	for i := range tr {
		if tr[i].ID == id && len(tr[i].Fingerprint) == 0 && strings.HasPrefix(tr[i].IP, signupIPPrefix) {
			s.fs.st.Trials = append(tr[:i:i], tr[i+1:]...)
			_ = s.fs.save()
			return
		}
	}
}
