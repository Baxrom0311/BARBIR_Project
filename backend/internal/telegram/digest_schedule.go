package telegram

import (
	"context"
	"log"
	"strconv"
	"strings"
	"time"
)

// defaultDigestHour is the local (Tashkent) hour the daily digest goes out when DIGEST_HOUR is unset or invalid.
const defaultDigestHour = 21

// DigestHourFromEnv parses DIGEST_HOUR (0-23); anything else falls back to defaultDigestHour.
func DigestHourFromEnv(raw string) int {
	h, err := strconv.Atoi(strings.TrimSpace(raw))
	if err != nil || h < 0 || h > 23 {
		return defaultDigestHour
	}
	return h
}

// DigestLocation returns Asia/Tashkent, or a fixed UTC+5 zone when the tz database is not available.
func DigestLocation() *time.Location {
	if loc, err := time.LoadLocation("Asia/Tashkent"); err == nil {
		return loc
	}
	return time.FixedZone("Asia/Tashkent", 5*60*60)
}

// NextDigestRun returns the next moment strictly after now at which the clock in loc shows hour:00.
// It is a pure function so the schedule can be tested without waiting.
func NextDigestRun(now time.Time, hour int, loc *time.Location) time.Time {
	local := now.In(loc)
	next := time.Date(local.Year(), local.Month(), local.Day(), hour, 0, 0, 0, loc)
	if !next.After(local) {
		next = time.Date(local.Year(), local.Month(), local.Day()+1, hour, 0, 0, 0, loc)
	}
	return next
}

// RunDailyDigest sends the digest once per day at hour (loc time) until ctx ends. Call it from main only when
// DAILY_DIGEST=true.
//
// There is no settings table to remember the last send, so double sends after a restart are prevented by the
// schedule itself: after a send (or at startup) the next run is always computed as strictly in the future, so a
// restart after today's hour waits for tomorrow. The trade-off: if the server is down exactly at the digest
// hour, that day's digest is skipped.
func (b *Bot) RunDailyDigest(ctx context.Context, hour int, loc *time.Location) {
	if b == nil {
		log.Printf("[digest] not started (no Telegram bot)")
		return
	}
	next := NextDigestRun(time.Now(), hour, loc)
	log.Printf("[digest] on, next run %s", next.Format(time.RFC3339))
	for {
		timer := time.NewTimer(time.Until(next))
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-timer.C:
		}
		b.sendDigestSafe()
		// Never schedule at or before the slot just served, even if the wall clock stepped backwards.
		from := time.Now()
		if from.Before(next) {
			from = next
		}
		next = NextDigestRun(from, hour, loc)
	}
}

// sendDigestSafe sends the digest and turns a panic into a log line so the scheduler loop survives.
func (b *Bot) sendDigestSafe() {
	defer func() {
		if r := recover(); r != nil {
			log.Printf("[digest] panic: %v", r)
		}
	}()
	b.SendDailyDigest()
}
