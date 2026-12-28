package license

import (
	"context"
	"fmt"
	"log"
	"time"
)

// The JSON registry stays the source of truth for every license check. The Postgres control tables (tenants,
// licenses, license_devices) only receive copies: once through the importer, and after every registry change
// through the optional mirror below. A mirror failure is logged and retried; it never fails or slows down a
// license request.

const (
	defaultMirrorDebounce = 2 * time.Second  // coalesces a burst of saves into one push
	mirrorRetryDelay      = 30 * time.Second // after a failed push
	mirrorTimeout         = 60 * time.Second // per push
)

// SnapshotLicense is a paid license with the opaque shop id it maps to ("lic-<hex>").
type SnapshotLicense struct {
	ShopID  string
	License License
}

// SnapshotTrial is a trial with its shop id ("trial-<id>").
type SnapshotTrial struct {
	ShopID string
	Trial  Trial
}

// Snapshot is a deep copy of the whole registry, with shop ids resolved (they need the server secret).
type Snapshot struct {
	Licenses []SnapshotLicense
	Trials   []SnapshotTrial
}

// MirrorFunc writes a snapshot somewhere else (the Postgres control tables). It must be idempotent: the same
// snapshot may be delivered more than once.
type MirrorFunc func(ctx context.Context, snap Snapshot) error

// Snapshot returns a deep copy of the registry. It needs the signer, because licensed shop ids are HMACs of
// the key under the server secret.
func (s *Service) Snapshot() (Snapshot, error) {
	if s == nil || s.signer == nil {
		return Snapshot{}, ErrNotConfigured
	}
	k := s.signer.ShopTokenKey()
	s.fs.mu.Lock()
	defer s.fs.mu.Unlock()
	snap := Snapshot{
		Licenses: make([]SnapshotLicense, 0, len(s.fs.st.Licenses)),
		Trials:   make([]SnapshotTrial, 0, len(s.fs.st.Trials)),
	}
	for _, l := range s.fs.st.Licenses {
		snap.Licenses = append(snap.Licenses, SnapshotLicense{ShopID: LicenseShopID(k, l.Key), License: l.clone()})
	}
	for _, t := range s.fs.st.Trials {
		snap.Trials = append(snap.Trials, SnapshotTrial{ShopID: "trial-" + t.ID, Trial: t.clone()})
	}
	return snap, nil
}

// StartMirror pushes a fresh snapshot to fn after every registry change, until ctx ends. Saves that come in
// quick succession are coalesced; a failed push is retried after mirrorRetryDelay. Only the first call
// installs a mirror; later calls are ignored. The push is best effort: changes in the last moments before
// shutdown can be missed, and the importer reconciles them.
func (s *Service) StartMirror(ctx context.Context, fn MirrorFunc) {
	if s == nil || fn == nil {
		return
	}
	wake := make(chan struct{}, 1)
	s.fs.mu.Lock()
	if s.fs.onSave != nil {
		s.fs.mu.Unlock()
		return
	}
	s.fs.onSave = func() {
		select {
		case wake <- struct{}{}:
		default: // a push is already queued; it will read the newest state
		}
	}
	s.fs.mu.Unlock()
	go s.runMirror(ctx, wake, fn)
}

func (s *Service) runMirror(ctx context.Context, wake chan struct{}, fn MirrorFunc) {
	debounce := s.mirrorDebounce
	if debounce <= 0 {
		debounce = defaultMirrorDebounce
	}
	for {
		select {
		case <-ctx.Done():
			return
		case <-wake:
		}
		if !sleepCtx(ctx, debounce) {
			return
		}
		// Saves made during the debounce are covered by the snapshot taken below.
		select {
		case <-wake:
		default:
		}
		if err := s.mirrorOnce(ctx, fn); err != nil {
			log.Printf("[license] Postgres mirror failed (JSON registry unaffected, retry in %s): %v", mirrorRetryDelay, err)
			if !sleepCtx(ctx, mirrorRetryDelay) {
				return
			}
			select {
			case wake <- struct{}{}:
			default:
			}
		}
	}
}

// mirrorOnce takes a snapshot and hands it to fn. A panic in fn is turned into an error: the mirror must never
// take the server down.
func (s *Service) mirrorOnce(ctx context.Context, fn MirrorFunc) (err error) {
	snap, err := s.Snapshot()
	if err != nil {
		return err
	}
	mctx, cancel := context.WithTimeout(ctx, mirrorTimeout)
	defer cancel()
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("mirror panic: %v", r)
		}
	}()
	return fn(mctx, snap)
}

func sleepCtx(ctx context.Context, d time.Duration) bool {
	t := time.NewTimer(d)
	defer t.Stop()
	select {
	case <-ctx.Done():
		return false
	case <-t.C:
		return true
	}
}

// clone returns a deep copy (fingerprint map and device id list are not shared with the registry).
func (t Trial) clone() Trial {
	out := t
	out.Fingerprint = t.Fingerprint.clone()
	if t.DeviceIDs != nil {
		out.DeviceIDs = append([]string(nil), t.DeviceIDs...)
	}
	return out
}
