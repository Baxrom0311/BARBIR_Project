package handlers

import (
	"fmt"
	"testing"
	"time"
)

func TestPublicLimiterPerIPWindowAndBoundedMemory(t *testing.T) {
	now := time.Date(2026, 12, 27, 12, 0, 0, 0, time.UTC)
	l := newPublicLimiter(3, time.Minute, 5)
	l.now = func() time.Time { return now }
	for i := 0; i < 3; i++ {
		if !l.allow("a") {
			t.Fatalf("hit %d refused", i)
		}
	}
	if l.allow("a") {
		t.Fatal("4th hit in the window allowed")
	}
	// fill the map to its cap: a new IP is refused while everyone is inside the window, known IPs keep working
	for i := 0; i < 4; i++ {
		if !l.allow(fmt.Sprintf("ip%d", i)) {
			t.Fatalf("ip%d refused", i)
		}
	}
	if l.size() != 5 || l.allow("newcomer") {
		t.Fatalf("cap not enforced: size %d", l.size())
	}
	if !l.allow("ip0") {
		t.Fatal("known IP refused at the cap")
	}
	// next window: expired entries are swept, budgets reset, the newcomer gets in
	now = now.Add(time.Minute)
	if !l.allow("newcomer") || !l.allow("a") {
		t.Fatal("new window")
	}
	if l.size() != 2 {
		t.Fatalf("sweep left %d entries", l.size())
	}
}

func TestPublicLimiterNeverGrowsPastTheCap(t *testing.T) {
	now := time.Date(2026, 12, 27, 12, 0, 0, 0, time.UTC)
	l := newPublicLimiter(1, time.Minute, 100)
	l.now = func() time.Time { return now }
	for i := 0; i < 10000; i++ {
		if i%500 == 0 {
			now = now.Add(10 * time.Second)
		}
		l.allow(fmt.Sprintf("10.0.%d.%d", i/256, i%256))
		if l.size() > 100 {
			t.Fatalf("size %d after %d IPs", l.size(), i)
		}
	}
}
