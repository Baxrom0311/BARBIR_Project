package models

import (
	"strings"
	"testing"
	"time"
)

func TestQRRotationNewer(t *testing.T) {
	a, b := strings.Repeat("a", 32), strings.Repeat("b", 32)
	if !QRRotationNewer("2026-12-27T10:00:00Z", a, "2026-12-27T09:00:00Z", b) {
		t.Fatal("newer rotation must win")
	}
	if QRRotationNewer("2026-12-27T09:00:00Z", b, "2026-12-27T10:00:00Z", a) {
		t.Fatal("older rotation must lose")
	}
	if !QRRotationNewer("2026-12-27T09:00:00Z", a, "", b) || QRRotationNewer("", b, "2026-12-27T09:00:00Z", a) {
		t.Fatal("missing rotated_at is the oldest")
	}
	// ties: larger token, same on every node
	if !QRRotationNewer("2026-12-27T09:00:00Z", b, "2026-12-27T09:00:00+00:00", a) || QRRotationNewer("", a, "", b) {
		t.Fatal("tie break")
	}
	if QRRotationNewer("", a, "", a) {
		t.Fatal("same token is not newer")
	}
}

func TestMergeQRMenuKeepsLastRotationAndLastTitle(t *testing.T) {
	t0 := time.Date(2026, 12, 27, 9, 0, 0, 0, time.UTC)
	rotated := QRMenuSettings{Token: strings.Repeat("n", 32), Title: "Kafe", RotatedAt: "2026-12-27T10:00:00Z"}
	stale := QRMenuSettings{Token: strings.Repeat("o", 32), Title: "Kafe Lavash", RotatedAt: "2026-12-27T08:00:00Z"}

	// a stale kassa pushes a newer title-only change with its old token: token stays, title applies
	out, at, changed := MergeQRMenu(rotated, t0.Add(time.Hour), stale, t0.Add(2*time.Hour))
	if !changed || out.Token != rotated.Token || out.RotatedAt != rotated.RotatedAt || out.Title != "Kafe Lavash" || !at.Equal(t0.Add(2*time.Hour)) {
		t.Fatalf("stale title push: %+v %v %v", out, at, changed)
	}
	// a late rotation (older updated_at) still replaces the token, the newer title stays
	out, at, changed = MergeQRMenu(stale, t0.Add(2*time.Hour), rotated, t0.Add(time.Hour))
	if !changed || out.Token != rotated.Token || out.Title != "Kafe Lavash" || !at.Equal(t0.Add(2*time.Hour)) {
		t.Fatalf("late rotation: %+v %v %v", out, at, changed)
	}
	// an older replay of the same state changes nothing
	if _, _, changed := MergeQRMenu(rotated, t0.Add(time.Hour), rotated, t0); changed {
		t.Fatal("replay changed")
	}
}
