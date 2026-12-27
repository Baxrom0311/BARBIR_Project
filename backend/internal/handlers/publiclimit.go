package handlers

import (
	"sync"
	"time"
)

// publicLimiter is the per-IP limiter of the public, unauthenticated guest routes (GET /menu/{token} cache misses,
// POST /menu/{token}/call). Unlike ipLimiter (license endpoints) its memory is bounded: one fixed-window counter per
// IP (not a slice of timestamps), expired windows are swept at most once per window (amortized O(1) per request),
// and the map never holds more than max IPs. While it is full of IPs that are all inside their window, a NEW IP is
// refused (fail closed: a flood from many addresses must not reach the database); known IPs keep their own budget.
type publicLimiter struct {
	mu        sync.Mutex
	limit     int
	window    time.Duration
	max       int
	buckets   map[string]publicBucket
	lastSweep time.Time
	now       func() time.Time
}

type publicBucket struct {
	start time.Time
	n     int
}

// publicLimiterMaxIPs bounds the tracked addresses (~100 bytes each: ~2 MB at the cap).
const publicLimiterMaxIPs = 20000

func newPublicLimiter(limit int, window time.Duration, max int) *publicLimiter {
	if max <= 0 {
		max = publicLimiterMaxIPs
	}
	return &publicLimiter{limit: limit, window: window, max: max, buckets: map[string]publicBucket{}, now: time.Now}
}

func (l *publicLimiter) sweepLocked(now time.Time) {
	for ip, b := range l.buckets {
		if now.Sub(b.start) >= l.window {
			delete(l.buckets, ip)
		}
	}
	l.lastSweep = now
}

func (l *publicLimiter) allow(ip string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := l.now()
	if now.Sub(l.lastSweep) >= l.window {
		l.sweepLocked(now)
	}
	if b, ok := l.buckets[ip]; ok && now.Sub(b.start) < l.window {
		if b.n >= l.limit {
			return false
		}
		b.n++
		l.buckets[ip] = b
		return true
	} else if !ok && len(l.buckets) >= l.max {
		l.sweepLocked(now)
		if len(l.buckets) >= l.max {
			return false
		}
	}
	l.buckets[ip] = publicBucket{start: now, n: 1}
	return true
}

// size is the number of tracked IPs (tests).
func (l *publicLimiter) size() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return len(l.buckets)
}
