package license

import (
	"crypto/subtle"
	"strings"
	"time"
)

// ShopInfo is the website-facing licensing state of one shop.
type ShopInfo struct {
	State    string     // trial | active | expired | revoked | unknown
	Plan     string     // trial | license | unknown
	EndsAt   *time.Time // nil when unknown or a license that was never activated
	DaysLeft *int
}

// ShopInfo describes a shop id as the registry sees it. Anything it cannot map (no registry, no signer, shop not
// found) is reported honestly as "unknown".
func (s *Service) ShopInfo(shopID string) ShopInfo {
	unknown := ShopInfo{State: "unknown", Plan: "unknown"}
	if s == nil || s.signer == nil {
		return unknown
	}
	now := s.now()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	finish := func(state, plan string, end time.Time) ShopInfo {
		out := ShopInfo{State: state, Plan: plan}
		if !end.IsZero() {
			e := end.UTC()
			d := daysLeft(now, end)
			out.EndsAt, out.DaysLeft = &e, &d
		}
		return out
	}
	switch {
	case strings.HasPrefix(shopID, "trial-"):
		id := strings.TrimPrefix(shopID, "trial-")
		for i := range s.fs.st.Trials {
			t := &s.fs.st.Trials[i]
			if t.ID != id {
				continue
			}
			switch {
			case t.Blocked:
				return finish("revoked", "trial", t.EndsAt)
			case !now.Before(t.EndsAt):
				return finish("expired", "trial", t.EndsAt)
			}
			return finish("trial", "trial", t.EndsAt)
		}
	case strings.HasPrefix(shopID, "lic-"):
		k := s.signer.ShopTokenKey()
		for i := range s.fs.st.Licenses {
			l := &s.fs.st.Licenses[i]
			if subtle.ConstantTimeCompare([]byte(LicenseShopID(k, l.Key)), []byte(shopID)) != 1 {
				continue
			}
			switch {
			case l.Status != "active":
				return finish("revoked", "license", l.ValidUntil)
			case !l.ValidUntil.IsZero() && !now.Before(l.ValidUntil):
				return finish("expired", "license", l.ValidUntil)
			}
			return finish("active", "license", l.ValidUntil)
		}
	}
	return unknown
}
