// Package license implements the 15-day trial and paid-license registry for Bari Biz! POS.
//
// Trust model: the *server* owns the trial clock. A device fingerprint (hashed hardware identifiers
// sent by the POS) is registered on the first trial request, so reinstalling the app or wiping its
// local database never grants a new trial. The POS only ever receives short-lived Ed25519-signed
// tokens bound to its fingerprint; it verifies them offline with an embedded public key.
package license

import (
	"errors"
	"time"
)

const (
	TrialDays           = 15
	RefreshWindow       = 7 * 24 * time.Hour // how long a signed license token stays "fresh"
	GracePeriod         = 7 * 24 * time.Hour // offline grace after the refresh window
	MaxTrialsPerIP      = 3
	TrialIPWindow       = 30 * 24 * time.Hour
	MinFingerprintParts = 2
	TokenVersion        = 1
)

// Fingerprint field names the POS may send (values are lowercase hex SHA-256 digests).
var FingerprintFields = []string{"machine_guid", "bios", "cpu", "disk", "mac"}

var (
	ErrInvalidFingerprint = errors.New("fingerprint_invalid")
	ErrTrialLimit         = errors.New("trial_limit")
	ErrInvalidKey         = errors.New("license_invalid")
	ErrRevoked            = errors.New("license_revoked")
	ErrExpired            = errors.New("license_expired")
	ErrDeviceLimit        = errors.New("device_limit")
	ErrNotActivated       = errors.New("not_activated")
	ErrNotConfigured      = errors.New("license_not_configured")
	ErrBlocked            = errors.New("device_blocked")
)

// Fingerprint maps field name -> hex SHA-256 of the identifier (the raw hardware id never leaves the PC).
type Fingerprint map[string]string

type Trial struct {
	ID          string      `json:"id"`
	Fingerprint Fingerprint `json:"fingerprint"`
	StartedAt   time.Time   `json:"started_at"`
	EndsAt      time.Time   `json:"ends_at"`
	IP          string      `json:"ip"`
	DeviceIDs   []string    `json:"device_ids"`
	LastSeen    time.Time   `json:"last_seen"`
	Blocked     bool        `json:"blocked"`
}

type Activation struct {
	DeviceID    string      `json:"device_id"`
	Fingerprint Fingerprint `json:"fingerprint"`
	IP          string      `json:"ip"`
	ActivatedAt time.Time   `json:"activated_at"`
	LastSeen    time.Time   `json:"last_seen"`
}

type License struct {
	Key          string       `json:"key"`
	Customer     string       `json:"customer"`
	DurationDays int          `json:"duration_days"`
	MaxDevices   int          `json:"max_devices"`
	Status       string       `json:"status"` // "active" | "revoked"
	CreatedAt    time.Time    `json:"created_at"`
	ValidUntil   time.Time    `json:"valid_until"` // zero until first activation
	Activations  []Activation `json:"activations"`
	Profile      *Profile     `json:"profile,omitempty"` // per-shop settings delivered inside the signed token
}

// Profile mirrors the POS ShopProfile; it rides inside the signed token so a shop cannot edit it.
type Profile struct {
	Fiscal         FiscalProfile `json:"fiscal"`
	EnforceMarking bool          `json:"enforce_marking"`
}

type FiscalProfile struct {
	Provider       string `json:"provider"` // "off" | "mock"
	TIN            string `json:"tin"`
	CashRegisterID string `json:"cash_register_id"`
}

// Claims is the signed token payload.
type Claims struct {
	Version int    `json:"v"`
	Kind    string `json:"kind"` // "trial" | "license"
	Key     string `json:"key,omitempty"`
	// TrialID is the server-generated id of the trial record (trial tokens only). The trial shop id derives
	// from it, never from the client-chosen device id.
	TrialID string `json:"trial_id,omitempty"`
	// ShopID is the opaque shop id of the token's shop ("lic-..." / "trial-..."). Optional: tokens issued
	// before it existed, and trial tokens given on a fuzzy fingerprint match, omit it.
	ShopID      string      `json:"shop_id,omitempty"`
	Customer    string      `json:"customer,omitempty"`
	DeviceID    string      `json:"device_id"`
	Fingerprint Fingerprint `json:"fp"`
	IssuedAt    int64       `json:"iat"`
	ValidUntil  int64       `json:"valid_until"` // trial end or license end
	RefreshBy   int64       `json:"refresh_by"`  // after this the POS must refresh online
	GraceUntil  int64       `json:"grace_until"` // hard offline limit
	Profile     *Profile    `json:"profile,omitempty"`
}

// Result is what the public endpoints return.
type Result struct {
	Status     string `json:"status"` // "trial" | "trial_expired" | "licensed"
	Token      string `json:"token,omitempty"`
	ServerTime int64  `json:"server_time"`
	ValidUntil int64  `json:"valid_until"`
	DaysLeft   int    `json:"days_left"`
	Customer   string `json:"customer,omitempty"`
	// ShopID is the tenant of this device: the opaque "lic-<hex>" id for a license (never the key), or
	// "trial-<trial id>" (server generated) for a trial. Empty on a fuzzy trial match.
	ShopID string `json:"shop_id"`
	// SyncToken is the per-shop cloud sync bearer token (empty when no token is issued, e.g. trial_expired).
	SyncToken string `json:"sync_token"`
}

// clone returns a deep copy (activation fingerprint maps and the profile are not shared with the registry).
func (l License) clone() License {
	out := l
	if l.Activations != nil {
		out.Activations = make([]Activation, len(l.Activations))
		for i, a := range l.Activations {
			a.Fingerprint = a.Fingerprint.clone()
			out.Activations[i] = a
		}
	}
	if l.Profile != nil {
		p := *l.Profile
		out.Profile = &p
	}
	return out
}

func (f Fingerprint) clone() Fingerprint {
	if f == nil {
		return nil
	}
	out := make(Fingerprint, len(f))
	for k, v := range f {
		out[k] = v
	}
	return out
}
