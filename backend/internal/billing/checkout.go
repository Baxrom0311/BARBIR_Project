package billing

import (
	"encoding/base64"
	"net/url"
	"strconv"
	"strings"
)

const (
	paymeCheckoutProd = "https://checkout.paycom.uz/"
	paymeCheckoutTest = "https://test.paycom.uz/"
	clickCheckout     = "https://my.click.uz/services/pay"
)

// PaymeCheckoutURL builds the Payme checkout link (GET form): the base64 of
// "m=<merchant id>;ac.invoice_id=<invoice id>;a=<amount in tiyin>[;c=<return url>]" appended to
// checkout.paycom.uz (test.paycom.uz in test mode). The ';' separated values must not contain ';' themselves,
// so a return URL with ';' is dropped.
func PaymeCheckoutURL(merchantID, invoiceID string, amountUZS int64, test bool, returnURL string) string {
	params := "m=" + merchantID + ";ac.invoice_id=" + invoiceID + ";a=" + strconv.FormatInt(amountUZS*100, 10)
	if returnURL != "" && !strings.Contains(returnURL, ";") {
		params += ";c=" + returnURL
	}
	base := paymeCheckoutProd
	if test {
		base = paymeCheckoutTest
	}
	return base + base64.StdEncoding.EncodeToString([]byte(params))
}

// ClickCheckoutURL builds the Click payment page link:
// https://my.click.uz/services/pay?service_id=&merchant_id=&amount=&transaction_param=<invoice id>[&return_url=].
// Click amounts are so'm.
func ClickCheckoutURL(serviceID, merchantID, invoiceID string, amountUZS int64, returnURL string) string {
	q := url.Values{}
	q.Set("service_id", serviceID)
	q.Set("merchant_id", merchantID)
	q.Set("amount", strconv.FormatInt(amountUZS, 10))
	q.Set("transaction_param", invoiceID)
	if returnURL != "" {
		q.Set("return_url", returnURL)
	}
	return clickCheckout + "?" + q.Encode()
}

// PayLinks are the checkout links of one open invoice (nil when the provider is not configured).
type PayLinks struct {
	Payme *string `json:"payme"`
	Click *string `json:"click"`
}

// Links builds the configured providers' checkout links for an invoice.
func (c Config) Links(inv Invoice) PayLinks {
	var out PayLinks
	if c.PaymeEnabled() {
		u := PaymeCheckoutURL(c.PaymeMerchantID, inv.ID, inv.AmountUZS, c.PaymeTest, c.ReturnURL)
		out.Payme = &u
	}
	if c.ClickEnabled() {
		u := ClickCheckoutURL(c.ClickServiceID, c.ClickMerchantID, inv.ID, inv.AmountUZS, c.ReturnURL)
		out.Click = &u
	}
	return out
}
