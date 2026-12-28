package billing

import (
	"strconv"
	"strings"
)

// Config is read from the environment once at start-up. Each provider is disabled while any of its settings is
// unset: its webhook answers 503 and no pay link is offered.
type Config struct {
	GraceDays   int    // BILLING_GRACE_DAYS (0..90, default 14)
	LicenseSync bool   // BILLING_LICENSE_SYNC=true: a paid invoice also extends licenses.json (ExtendShopUntil)
	TrialPlan   string // BILLING_TRIAL_PLAN: plan of an admin-started trial (default "dokon")
	ReturnURL   string // BILLING_RETURN_URL: where Payme / Click send the payer back (optional)

	PaymeMerchantID string // PAYME_MERCHANT_ID
	PaymeKey        string // PAYME_MERCHANT_KEY (Basic auth password Payme sends; test key in test mode)
	PaymeTest       bool   // PAYME_TEST_MODE=true: checkout on test.paycom.uz

	ClickServiceID  string // CLICK_SERVICE_ID
	ClickMerchantID string // CLICK_MERCHANT_ID
	ClickSecret     string // CLICK_SECRET_KEY
}

// PaymeEnabled reports whether the Payme Merchant API and checkout links are configured.
func (c Config) PaymeEnabled() bool { return c.PaymeMerchantID != "" && c.PaymeKey != "" }

// ClickEnabled reports whether the Click SHOP API and checkout links are configured.
func (c Config) ClickEnabled() bool {
	return c.ClickServiceID != "" && c.ClickMerchantID != "" && c.ClickSecret != ""
}

// ConfigFromEnv reads the billing settings.
func ConfigFromEnv(getenv func(string) string) Config {
	get := func(k string) string { return strings.TrimSpace(getenv(k)) }
	c := Config{
		GraceDays:       DefaultGraceDays,
		LicenseSync:     strings.EqualFold(get("BILLING_LICENSE_SYNC"), "true"),
		TrialPlan:       get("BILLING_TRIAL_PLAN"),
		ReturnURL:       get("BILLING_RETURN_URL"),
		PaymeMerchantID: get("PAYME_MERCHANT_ID"),
		PaymeKey:        get("PAYME_MERCHANT_KEY"),
		PaymeTest:       strings.EqualFold(get("PAYME_TEST_MODE"), "true"),
		ClickServiceID:  get("CLICK_SERVICE_ID"),
		ClickMerchantID: get("CLICK_MERCHANT_ID"),
		ClickSecret:     get("CLICK_SECRET_KEY"),
	}
	if n, err := strconv.Atoi(get("BILLING_GRACE_DAYS")); err == nil && n >= 0 && n <= 90 {
		c.GraceDays = n
	}
	if c.TrialPlan == "" {
		c.TrialPlan = "dokon"
	}
	return c
}
