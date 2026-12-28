package billing

import (
	"encoding/base64"
	"net/url"
	"strings"
	"testing"
	"time"
)

func day(y int, m time.Month, d int) time.Time { return time.Date(y, m, d, 10, 0, 0, 0, time.UTC) }

func TestInvoiceNumbering(t *testing.T) {
	cases := map[string]string{
		InvoiceNumber(2027, 123):     "BB-2027-000123",
		InvoiceNumber(2027, 1):       "BB-2027-000001",
		InvoiceNumber(2026, 999999):  "BB-2026-999999",
		InvoiceNumber(2026, 1000000): "BB-2026-1000000", // widens, never wraps
	}
	for got, want := range cases {
		if got != want {
			t.Errorf("got %s want %s", got, want)
		}
	}
	// the year follows Tashkent (UTC+5): 31 Dec 20:00 UTC is already 1 Jan
	if y := InvoiceYear(time.Date(2026, 12, 31, 20, 0, 0, 0, time.UTC)); y != 2027 {
		t.Errorf("year in Tashkent: %d", y)
	}
	if y := InvoiceYear(time.Date(2026, 12, 31, 18, 59, 0, 0, time.UTC)); y != 2026 {
		t.Errorf("year before Tashkent midnight: %d", y)
	}
}

func TestPriceFor(t *testing.T) {
	dokon := Plan{Code: "dokon", PriceUZS: 149000}
	if a, m, err := PriceFor(dokon, CycleMonthly); err != nil || a != 149000 || m != 1 {
		t.Fatalf("monthly: %d %d %v", a, m, err)
	}
	if a, m, err := PriceFor(dokon, CycleAnnual); err != nil || a != 1490000 || m != 12 {
		t.Fatalf("annual = 10 months for 12: %d %d %v", a, m, err)
	}
	if _, _, err := PriceFor(dokon, "weekly"); err != ErrBadCycle {
		t.Fatalf("bad cycle: %v", err)
	}
	if _, _, err := PriceFor(Plan{Code: "bepul"}, CycleMonthly); err != ErrBadPlan {
		t.Fatalf("free plan cannot be invoiced: %v", err)
	}
}

func TestAddMonthsClampsDay(t *testing.T) {
	cases := []struct {
		in   time.Time
		n    int
		want time.Time
	}{
		{day(2027, 1, 31), 1, day(2027, 2, 28)},
		{day(2028, 1, 31), 1, day(2028, 2, 29)},
		{day(2027, 3, 31), 1, day(2027, 4, 30)},
		{day(2027, 1, 15), 12, day(2028, 1, 15)},
		{day(2027, 12, 31), 2, day(2028, 2, 29)},
	}
	for _, c := range cases {
		if got := AddMonths(c.in, c.n); !got.Equal(c.want) {
			t.Errorf("AddMonths(%s, %d) = %s, want %s", c.in, c.n, got, c.want)
		}
	}
}

func TestPaidPeriod(t *testing.T) {
	now := day(2027, 3, 10)
	// no subscription: from now
	s, e := PaidPeriod(nil, 1, now, 14)
	if !s.Equal(now) || !e.Equal(day(2027, 4, 10)) {
		t.Fatalf("new: %s %s", s, e)
	}
	// running active period: paying early stacks on its end
	act := &Subscription{Status: StatusActive, PeriodEnd: day(2027, 3, 20)}
	s, e = PaidPeriod(act, 12, now, 14)
	if !s.Equal(day(2027, 3, 20)) || !e.Equal(day(2028, 3, 20)) {
		t.Fatalf("early renewal: %s %s", s, e)
	}
	// trialing: the remaining trial is kept
	tr := &Subscription{Status: StatusTrialing, PeriodEnd: day(2027, 3, 15)}
	if s, _ = PaidPeriod(tr, 1, now, 14); !s.Equal(day(2027, 3, 15)) {
		t.Fatalf("trial: %s", s)
	}
	// past_due within the grace: continues from the old end (grace days are not free)
	g := day(2027, 3, 19)
	pd := &Subscription{Status: StatusPastDue, PeriodEnd: day(2027, 3, 5), GraceUntil: &g}
	if s, _ = PaidPeriod(pd, 1, now, 14); !s.Equal(day(2027, 3, 5)) {
		t.Fatalf("past_due: %s", s)
	}
	// suspended / canceled: from now
	for _, st := range []string{StatusSuspended, StatusCanceled} {
		sub := &Subscription{Status: st, PeriodEnd: day(2027, 1, 1)}
		if s, _ = PaidPeriod(sub, 1, now, 14); !s.Equal(now) {
			t.Fatalf("%s: %s", st, s)
		}
	}
	// active but the grace is long over (reconciler did not run): from now
	old := &Subscription{Status: StatusActive, PeriodEnd: day(2027, 1, 1)}
	if s, _ = PaidPeriod(old, 1, now, 14); !s.Equal(now) {
		t.Fatalf("stale active: %s", s)
	}
}

func TestTransitionStateMachine(t *testing.T) {
	end := day(2027, 3, 1)
	active := Subscription{Status: StatusActive, PeriodEnd: end}

	if st, _, ch := Transition(active, 149000, end.Add(-time.Second), 14); ch || st != StatusActive {
		t.Fatalf("before end: %s %v", st, ch)
	}
	st, g, ch := Transition(active, 149000, end, 14)
	if !ch || st != StatusPastDue || g == nil || !g.Equal(end.AddDate(0, 0, 14)) {
		t.Fatalf("at end: %s %v %v", st, g, ch)
	}
	pd := Subscription{Status: StatusPastDue, PeriodEnd: end, GraceUntil: g}
	if st, _, ch := Transition(pd, 149000, g.Add(-time.Second), 14); ch || st != StatusPastDue {
		t.Fatalf("within grace: %s %v", st, ch)
	}
	if st, _, ch := Transition(pd, 149000, *g, 14); !ch || st != StatusSuspended {
		t.Fatalf("grace over: %s %v", st, ch)
	}
	// past_due without grace_until gets one
	if st, g2, ch := Transition(Subscription{Status: StatusPastDue, PeriodEnd: end}, 149000, end.Add(time.Hour), 7); !ch || st != StatusPastDue || !g2.Equal(end.AddDate(0, 0, 7)) {
		t.Fatalf("grace backfill: %s %v %v", st, g2, ch)
	}
	// a trial behaves the same
	if st, _, ch := Transition(Subscription{Status: StatusTrialing, PeriodEnd: end}, 149000, end, 14); !ch || st != StatusPastDue {
		t.Fatalf("trial end: %s %v", st, ch)
	}
	// cancel at period end: canceled, never past_due
	if st, _, ch := Transition(Subscription{Status: StatusActive, PeriodEnd: end, CancelAtPeriodEnd: true}, 149000, end, 14); !ch || st != StatusCanceled {
		t.Fatalf("cancel at end: %s %v", st, ch)
	}
	// reconciler down for longer than the grace: straight to suspended
	if st, _, ch := Transition(active, 149000, end.AddDate(0, 0, 30), 14); !ch || st != StatusSuspended {
		t.Fatalf("long outage: %s %v", st, ch)
	}
	// zero grace: suspended at period end
	if st, _, ch := Transition(active, 149000, end, 0); !ch || st != StatusSuspended {
		t.Fatalf("zero grace: %s %v", st, ch)
	}
	// free plans never expire; terminal states stay
	if _, _, ch := Transition(active, 0, end.AddDate(1, 0, 0), 14); ch {
		t.Fatal("free plan must not expire")
	}
	for _, s := range []string{StatusSuspended, StatusCanceled} {
		if _, _, ch := Transition(Subscription{Status: s, PeriodEnd: end}, 149000, end.AddDate(1, 0, 0), 14); ch {
			t.Fatalf("%s must be terminal for the reconciler", s)
		}
	}
}

func TestCloudAllowedPolicy(t *testing.T) {
	if !CloudAllowed(nil, nil) {
		t.Fatal("never-billed shop must keep cloud features")
	}
	cloud := &Plan{Code: "dokon", Limits: map[string]any{"cloud": true}}
	free := &Plan{Code: "bepul", Limits: map[string]any{"cloud": false}}
	for st, want := range map[string]bool{
		StatusTrialing: true, StatusActive: true, StatusPastDue: true, StatusSuspended: false, StatusCanceled: false,
	} {
		if got := CloudAllowed(&Subscription{Status: st}, cloud); got != want {
			t.Errorf("%s: %v want %v", st, got, want)
		}
	}
	if CloudAllowed(&Subscription{Status: StatusActive}, free) {
		t.Error("a plan without cloud must not get cloud features")
	}
	if !CloudAllowed(&Subscription{Status: StatusActive}, &Plan{Code: "x"}) {
		t.Error("limits without a cloud key default to allowed")
	}
}

func TestTenantStatusMapping(t *testing.T) {
	for in, want := range map[string]string{
		StatusTrialing: "trial", StatusActive: "active", StatusPastDue: "past_due", StatusSuspended: "suspended", StatusCanceled: "churned",
	} {
		if got := TenantStatus(in); got != want {
			t.Errorf("%s -> %s want %s", in, got, want)
		}
	}
}

func TestPaymeCheckoutURL(t *testing.T) {
	u := PaymeCheckoutURL("5e730e8e0b852a417aa49ceb", "0190a0b2-0000-7000-8000-000000000001", 149000, false, "")
	if !strings.HasPrefix(u, "https://checkout.paycom.uz/") {
		t.Fatalf("prod host: %s", u)
	}
	raw, err := base64.StdEncoding.DecodeString(strings.TrimPrefix(u, "https://checkout.paycom.uz/"))
	if err != nil {
		t.Fatal(err)
	}
	if got, want := string(raw), "m=5e730e8e0b852a417aa49ceb;ac.invoice_id=0190a0b2-0000-7000-8000-000000000001;a=14900000"; got != want {
		t.Fatalf("payload %q want %q", got, want)
	}
	u = PaymeCheckoutURL("m1", "inv", 1000, true, "https://baribiz.uz/kabinet")
	raw, _ = base64.StdEncoding.DecodeString(strings.TrimPrefix(u, "https://test.paycom.uz/"))
	if !strings.HasPrefix(u, "https://test.paycom.uz/") || string(raw) != "m=m1;ac.invoice_id=inv;a=100000;c=https://baribiz.uz/kabinet" {
		t.Fatalf("test mode: %s %q", u, raw)
	}
	// a ';' in the return URL would corrupt the parameter list: dropped
	u = PaymeCheckoutURL("m1", "inv", 1000, false, "https://x/;a=1")
	raw, _ = base64.StdEncoding.DecodeString(strings.TrimPrefix(u, "https://checkout.paycom.uz/"))
	if strings.Contains(string(raw), "c=") {
		t.Fatalf("return url with ';' must be dropped: %q", raw)
	}
}

func TestClickCheckoutURL(t *testing.T) {
	u := ClickCheckoutURL("123", "456", "inv-1", 149000, "https://baribiz.uz/k?a=1")
	p, err := url.Parse(u)
	if err != nil {
		t.Fatal(err)
	}
	if p.Scheme+"://"+p.Host+p.Path != "https://my.click.uz/services/pay" {
		t.Fatalf("base: %s", u)
	}
	q := p.Query()
	if q.Get("service_id") != "123" || q.Get("merchant_id") != "456" || q.Get("amount") != "149000" ||
		q.Get("transaction_param") != "inv-1" || q.Get("return_url") != "https://baribiz.uz/k?a=1" {
		t.Fatalf("query: %v", q)
	}
}

func TestConfigFromEnv(t *testing.T) {
	env := map[string]string{}
	get := func(k string) string { return env[k] }
	c := ConfigFromEnv(get)
	if c.GraceDays != 14 || c.LicenseSync || c.PaymeEnabled() || c.ClickEnabled() || c.TrialPlan != "dokon" {
		t.Fatalf("defaults: %+v", c)
	}
	if l := c.Links(Invoice{ID: "x", AmountUZS: 1}); l.Payme != nil || l.Click != nil {
		t.Fatal("no links while providers are disabled")
	}
	env = map[string]string{
		"BILLING_GRACE_DAYS": "7", "BILLING_LICENSE_SYNC": "true", "PAYME_MERCHANT_ID": "m", "PAYME_MERCHANT_KEY": "k",
		"PAYME_TEST_MODE": "true", "CLICK_SERVICE_ID": "1", "CLICK_MERCHANT_ID": "2", "CLICK_SECRET_KEY": "s",
	}
	c = ConfigFromEnv(get)
	if c.GraceDays != 7 || !c.LicenseSync || !c.PaymeEnabled() || !c.PaymeTest || !c.ClickEnabled() {
		t.Fatalf("set: %+v", c)
	}
	if l := c.Links(Invoice{ID: "x", AmountUZS: 1}); l.Payme == nil || l.Click == nil || !strings.HasPrefix(*l.Payme, "https://test.paycom.uz/") {
		t.Fatalf("links: %+v", l)
	}
	env["CLICK_SECRET_KEY"] = ""
	env["BILLING_GRACE_DAYS"] = "999"
	c = ConfigFromEnv(get)
	if c.ClickEnabled() || c.GraceDays != 14 {
		t.Fatalf("partial click / bad grace: %+v", c)
	}
}
