package license

import (
	"crypto/subtle"
	"strings"
	"time"
)

// ExtendShopUntil moves the end of a shop's trial or paid license to at least until (billing: a paid invoice
// extends the license to the end of the paid period plus the billing grace). It never shortens anything, so
// calling it again with the same or an earlier date is a no-op; that makes it safe for the billing reconciler to
// call on every run. It returns the resulting end. A revoked license stays revoked (ErrRevoked), a blocked trial
// stays blocked (ErrBlocked) and an unknown shop is ErrInvalidKey. A paid license that was never activated gets
// its end date set directly: the first activation keeps a non-zero ValidUntil.
func (s *Service) ExtendShopUntil(shopID string, until time.Time) (time.Time, error) {
	if s == nil || s.signer == nil {
		return time.Time{}, ErrNotConfigured
	}
	until = until.UTC()
	s.mu.Lock()
	defer s.mu.Unlock()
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
				return t.EndsAt, ErrBlocked
			}
			if !until.After(t.EndsAt) {
				return t.EndsAt, nil
			}
			t.EndsAt = until
			if err := s.fs.save(); err != nil {
				return time.Time{}, err
			}
			return t.EndsAt, nil
		}
	case strings.HasPrefix(shopID, "lic-"):
		k := s.signer.ShopTokenKey()
		for i := range s.fs.st.Licenses {
			l := &s.fs.st.Licenses[i]
			if subtle.ConstantTimeCompare([]byte(LicenseShopID(k, l.Key)), []byte(shopID)) != 1 {
				continue
			}
			if l.Status != "active" {
				return l.ValidUntil, ErrRevoked
			}
			if !l.ValidUntil.IsZero() && !until.After(l.ValidUntil) {
				return l.ValidUntil, nil
			}
			l.ValidUntil = until
			if err := s.fs.save(); err != nil {
				return time.Time{}, err
			}
			return l.ValidUntil, nil
		}
	}
	return time.Time{}, ErrInvalidKey
}
