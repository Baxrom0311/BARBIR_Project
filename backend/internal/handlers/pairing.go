package handlers

import (
	"encoding/base64"
	"fmt"
	"html"
	"net"
	"net/http"
	"net/url"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/version"
	qrcode "github.com/skip2/go-qrcode"
)

type PairingPayload struct {
	URL   string `json:"url"`
	Token string `json:"token"`
	Store string `json:"store"`
	URI   string `json:"uri"`
}

const defaultProductionBaseURL = "https://pos.baribiz.uz"

func (a *API) effectiveBaseURL(r *http.Request) string {
	pub := strings.TrimRight(strings.TrimSpace(a.PublicBaseURL), "/")
	if pub != "" && !strings.EqualFold(pub, "local") && !strings.EqualFold(pub, "auto") {
		return pub
	}

	// If accessed through a reverse proxy / public domain (not localhost), honor its host.
	if r != nil {
		if host := strings.TrimSpace(r.Host); host != "" &&
			!strings.HasPrefix(host, "127.0.0.1") &&
			!strings.HasPrefix(host, "localhost") &&
			!strings.HasPrefix(host, "[::1]") {
			scheme := "http"
			if r.TLS != nil || strings.EqualFold(r.Header.Get("X-Forwarded-Proto"), "https") {
				scheme = "https"
			}
			return fmt.Sprintf("%s://%s", scheme, host)
		}
	}

	if strings.EqualFold(pub, "local") {
		port := strings.TrimSpace(a.Port)
		if port == "" {
			port = "8080"
		}
		return fmt.Sprintf("http://%s:%s", detectLANIP(), port)
	}

	return defaultProductionBaseURL
}

func (a *API) handleRoot(w http.ResponseWriter, r *http.Request) {
	base := a.effectiveBaseURL(r)
	writeJSON(w, http.StatusOK, map[string]any{
		"service":  "baribiz-server",
		"status":   "ok",
		"version":  version.Version,
		"base_url": base,
		"endpoints": map[string]string{
			"health":           base + "/health",
			"pair_qr":          base + "/pair",
			"pairing_json":     base + "/api/v1/pairing",
			"sync_push":        base + "/api/v1/sync/push",
			"sync_pull":        base + "/api/v1/sync/pull",
			"devices":          base + "/api/v1/devices",
			"products":         base + "/api/v1/products",
			"movements":        base + "/api/v1/movements",
			"dashboard_today":  base + "/api/v1/dashboard/today",
			"dashboard_debts":  base + "/api/v1/dashboard/debts",
			"dashboard_stats":  base + "/api/v1/dashboard/stats",
			"telemetry_crash":  base + "/api/v1/telemetry/crash",
			"updates_latest":   base + "/api/v1/updates/latest",
			"updates_download": base + "/api/v1/updates/download/{filename}",
		},
	})
}

// pairingToken is the sync token handed to a phone: the caller's per-shop token, or the legacy one for "default".
// A non-default shop NEVER receives the global SYNC_TOKEN (that would make the phone the default shop): when the
// per-shop token cannot be minted (licensing not configured) the result is "" and the caller answers 503. No
// shop at all (missing context) never falls back to the global token either.
func (a *API) pairingToken(shop string) string {
	switch shop {
	case "":
		return ""
	case db.DefaultShop:
		return a.SyncToken
	}
	return a.License.MintSyncToken(shop)
}

// pairingUnavailable reports a shop that has no usable pairing token (see pairingToken).
func (a *API) pairingUnavailable(shop string) bool {
	return shop != db.DefaultShop && a.pairingToken(shop) == ""
}

func (a *API) buildPairingPayload(r *http.Request, shop string) PairingPayload {
	baseURL := a.effectiveBaseURL(r)
	token := a.pairingToken(shop)

	store := "Bari Biz!"
	q := url.Values{}
	q.Set("url", baseURL)
	if token != "" {
		q.Set("token", token)
	}
	q.Set("store", store)
	uri := "baribiz://pair?" + q.Encode()

	return PairingPayload{
		URL:   baseURL,
		Token: token,
		Store: store,
		URI:   uri,
	}
}

func (a *API) handlePairingJSON(w http.ResponseWriter, r *http.Request) {
	if shop := db.ShopFrom(r.Context()); a.pairingUnavailable(shop) {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "pairing_unavailable"})
		return
	}
	writeJSON(w, http.StatusOK, a.buildPairingPayload(r, db.ShopFrom(r.Context())))
}

func (a *API) handlePairingPage(w http.ResponseWriter, r *http.Request) {
	// Security: allow viewing the pairing QR page without auth ONLY from direct (non-proxied) localhost,
	// or remotely when presenting the valid SYNC_TOKEN via the Bearer header.
	// The token is NEVER accepted via ?token= (it would leak into proxy/access logs and browser history).
	shop := db.DefaultShop
	if !a.isLoopbackRequest(r) {
		var ok bool
		if shop, ok = a.authenticate(bearer(r)); !ok {
			http.Error(w, "QR ulash sahifasi faqat server kompyuteridan (localhost) yoki Authorization: Bearer token bilan ochiladi", http.StatusForbidden)
			return
		}
	}

	if a.pairingUnavailable(shop) {
		http.Error(w, "Ulash tokeni hozir mavjud emas (litsenziya sozlanmagan)", http.StatusServiceUnavailable)
		return
	}
	payload := a.buildPairingPayload(r, shop)
	pngBytes, err := qrcode.Encode(payload.URI, qrcode.Medium, 320)
	if err != nil {
		http.Error(w, "QR yaratishda xatolik", http.StatusInternalServerError)
		return
	}
	b64 := base64.StdEncoding.EncodeToString(pngBytes)

	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	fmt.Fprintf(w, `<!doctype html>
<html lang="uz">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Bari Biz! — Mobil Ulash (QR)</title>
<style>
  body { margin:0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background:#09090b; color:#fafafa; display:flex; align-items:center; justify-content:center; min-height:100vh; padding:24px; box-sizing:border-box; }
  .card { background:#141417; border:1px solid #27272a; border-radius:24px; padding:32px; max-width:420px; width:100%%; text-align:center; box-shadow:0 20px 50px rgba(0,0,0,0.5); }
  .brand { font-size:22px; font-weight:900; letter-spacing:0.5px; margin-bottom:4px; }
  .brand span { color:#f97316; }
  .sub { color:#a1a1aa; font-size:13px; margin-bottom:24px; }
  .qr-wrap { background:#ffffff; padding:16px; border-radius:18px; display:inline-block; margin-bottom:20px; }
  .qr-wrap img { display:block; width:260px; height:260px; }
  .url-pill { background:#1c2029; border:1px solid #282d38; border-radius:12px; padding:10px 14px; font-family:monospace; font-size:13px; color:#10b981; word-break:break-all; margin-bottom:18px; }
  .steps { text-align:left; font-size:13px; color:#d4d4d8; line-height:1.65; margin:0; padding-left:18px; }
  .steps li { margin-bottom:4px; }
</style>
</head>
<body>
  <div class="card">
    <div class="brand">BARI BIZ<span>!</span></div>
    <div class="sub">Mobil ilovani QR-kod orqali bir soniyada ulang</div>
    <div class="qr-wrap">
      <img src="data:image/png;base64,%s" alt="Bari Biz Pairing QR" />
    </div>
    <div class="url-pill">%s</div>
    <ol class="steps">
      <li>Telefon va kompyuter bitta <b>Wi-Fi</b> tarmog'ida ekanini tekshiring.</li>
      <li>Telefonda <b>Bari Biz!</b> ilovasini oching va tepada <b>QR Ulash</b> belgisini bosing.</li>
      <li>Ushbu QR-kodga kamerani qarating — server manzili va token avtomatik saqlanadi.</li>
    </ol>
  </div>
</body>
</html>`, b64, html.EscapeString(payload.URL))
}

// isLocalHost reports whether a Host header names this machine itself (localhost / 127.0.0.1 / ::1).
func isLocalHost(hostHeader string) bool {
	h := strings.TrimSpace(hostHeader)
	if host, _, err := net.SplitHostPort(h); err == nil {
		h = host
	}
	h = strings.ToLower(strings.Trim(h, "[]"))
	return h == "localhost" || h == "127.0.0.1" || h == "::1"
}

// isLoopbackRequest decides whether /pair may be shown without a token. It is deliberately strict:
//   - never when the server is configured to sit behind a reverse proxy (LICENSE_TRUST_PROXY): the proxy
//     connects from 127.0.0.1 for EVERY internet client, and plain nginx/caddy proxy_pass adds no
//     forwarding headers that we could detect;
//   - never when any forwarding header is present;
//   - the TCP peer must be loopback AND the Host header must name the local machine (a proxied public
//     request carries the public domain as Host).
func (a *API) isLoopbackRequest(r *http.Request) bool {
	if a.LicenseTrustProxy {
		return false
	}
	if r.Header.Get("X-Forwarded-For") != "" ||
		r.Header.Get("X-Forwarded-Host") != "" ||
		r.Header.Get("X-Real-IP") != "" ||
		r.Header.Get("CF-Connecting-IP") != "" ||
		r.Header.Get("Forwarded") != "" {
		return false
	}
	if !isLocalHost(r.Host) {
		return false
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	ip := net.ParseIP(strings.Trim(host, "[]"))
	return ip != nil && ip.IsLoopback()
}

func detectLANIP() string {
	ifaces, err := net.Interfaces()
	if err != nil {
		return "127.0.0.1"
	}
	var fallback string
	for _, iface := range ifaces {
		if iface.Flags&net.FlagUp == 0 || iface.Flags&net.FlagLoopback != 0 {
			continue
		}
		name := strings.ToLower(iface.Name)
		if strings.Contains(name, "vethernet") || strings.Contains(name, "docker") || strings.Contains(name, "wsl") {
			continue
		}
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, addr := range addrs {
			var ip net.IP
			switch v := addr.(type) {
			case *net.IPNet:
				ip = v.IP
			case *net.IPAddr:
				ip = v.IP
			}
			if ip == nil || ip.IsLoopback() {
				continue
			}
			v4 := ip.To4()
			if v4 == nil || v4.IsLinkLocalUnicast() {
				continue
			}
			s := v4.String()
			if strings.HasPrefix(s, "192.168.") || strings.HasPrefix(s, "10.") {
				return s
			}
			if fallback == "" {
				fallback = s
			}
		}
	}
	if fallback != "" {
		return fallback
	}
	return "127.0.0.1"
}
