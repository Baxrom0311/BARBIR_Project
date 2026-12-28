package handlers

import (
	"bytes"
	"encoding/json"
	"html/template"
	"log"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Public QR menu: GET /menu/{token} (HTML) and GET /menu/{token}.json. No auth: the random per-shop token (synced by
// the kassa as cafe_config kind qr_menu) is the only key. See docs/superpowers/specs/2026-12-27-cafe-qr-menu.md.

const (
	// qrMenuMaxAge is the browser / proxy cache lifetime of a menu page (a stop-list change shows within a minute).
	qrMenuMaxAge = "public, max-age=60"
	// qrMenuCacheTTL is how long the server keeps a rendered page per token.
	qrMenuCacheTTL = 30 * time.Second
	// qrMenuCacheMax bounds the rendered-page cache (entries; the map is reset when it overflows).
	qrMenuCacheMax = 1000
	// qrMenuMissPerMinute: store reads (cache misses, unknown tokens) allowed per client IP and minute.
	qrMenuMissPerMinute = 60
	// qrMenuCSP: the page has no scripts and no external resources at all. The only form (a table card's guest call,
	// qrcall.go) posts back to this server.
	qrMenuCSP = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
)

type qrMenuEntry struct {
	body    []byte
	ctype   string
	expires time.Time
}

type qrMenuCache struct {
	mu      sync.Mutex
	entries map[string]qrMenuEntry
	limiter *publicLimiter
	// callLimiter bounds guest calls (POST /menu/{token}/call) per client IP, see qrcall.go.
	callLimiter *publicLimiter
}

func (a *API) qrMenuCache() *qrMenuCache {
	a.qrMenuInit.Do(func() {
		a.qrMenu = &qrMenuCache{
			entries:     map[string]qrMenuEntry{},
			limiter:     newPublicLimiter(qrMenuMissPerMinute, time.Minute, publicLimiterMaxIPs),
			callLimiter: newPublicLimiter(qrCallPerIPWindow, qrCallWindow, publicLimiterMaxIPs),
		}
	})
	return a.qrMenu
}

func (c *qrMenuCache) get(key string, now time.Time) (qrMenuEntry, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.entries[key]
	if !ok || now.After(e.expires) {
		return qrMenuEntry{}, false
	}
	return e, true
}

func (c *qrMenuCache) put(key string, e qrMenuEntry, now time.Time) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if len(c.entries) >= qrMenuCacheMax {
		for k, v := range c.entries {
			if now.After(v.expires) {
				delete(c.entries, k)
			}
		}
		if len(c.entries) >= qrMenuCacheMax {
			c.entries = map[string]qrMenuEntry{}
		}
	}
	c.entries[key] = e
}

// handleQRMenu: GET /menu/{token} -> HTML menu, GET /menu/{token}.json -> models.QRMenu. Unknown token, a shop that
// switched the module off (or is not a cafe / fast-food) -> 404 page in Uzbek. A table card adds ?t={ref}: a known
// active table shows "Stol: <name>" and, with qr_call on, the two guest call buttons; an unknown ref shows the plain
// menu (never an error, the menu itself is public).
func (a *API) handleQRMenu(w http.ResponseWriter, r *http.Request) {
	token := r.PathValue("token")
	asJSON := strings.HasSuffix(token, ".json")
	token = strings.TrimSuffix(token, ".json")
	w.Header().Set("Content-Security-Policy", qrMenuCSP)
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Robots-Tag", "noindex")
	if !models.ValidQRMenuToken(token) {
		qrMenuNotFound(w, asJSON)
		return
	}
	cache := a.qrMenuCache()
	now := time.Now()
	key := token
	if asJSON {
		key += ".json"
	}
	ref := r.URL.Query().Get("t")
	if models.ValidQRTableRef(ref) {
		key += "?t=" + ref
	} else {
		ref = ""
	}
	if e, ok := cache.get(key, now); ok {
		qrMenuWrite(w, e)
		return
	}
	if !cache.limiter.allow(a.clientIP(r)) {
		w.Header().Set("Retry-After", "60")
		qrMenuError(w, asJSON, http.StatusTooManyRequests, "Juda ko'p so'rov. Birozdan keyin qayta urinib ko'ring.")
		return
	}
	qs, ok := a.Store.(db.QRMenuStore)
	if !ok {
		qrMenuNotFound(w, asJSON)
		return
	}
	src, found, err := qs.QRMenuByToken(r.Context(), token)
	if err != nil {
		log.Printf("[qrmenu] lookup failed: %v", err)
		qrMenuError(w, asJSON, http.StatusServiceUnavailable, "Menyu vaqtincha ochilmadi. Birozdan keyin qayta urinib ko'ring.")
		return
	}
	if !found || !models.QRMenuEnabled(src.Features) {
		qrMenuNotFound(w, asJSON)
		return
	}
	menu := models.BuildQRMenu(src, time.Now().In(qrMenuZone).Format("2006-01-02"))
	view := qrMenuView{QRMenu: menu, Token: token}
	if ref != "" {
		if t, ok := models.FindQRTable(token, src.Tables, ref); ok {
			view.Table = t.Label
			view.Calls = models.QRCallEnabled(src.Features)
			view.Ref = ref
		}
	}
	var e qrMenuEntry
	if asJSON {
		body, err := json.Marshal(view.QRMenu)
		if err != nil {
			qrMenuError(w, true, http.StatusInternalServerError, "Xatolik")
			return
		}
		e = qrMenuEntry{body: body, ctype: "application/json; charset=utf-8"}
	} else {
		var buf bytes.Buffer
		if err := qrMenuPage.Execute(&buf, view); err != nil {
			log.Printf("[qrmenu] render failed: %v", err)
			qrMenuError(w, false, http.StatusInternalServerError, "Xatolik")
			return
		}
		e = qrMenuEntry{body: buf.Bytes(), ctype: "text/html; charset=utf-8"}
	}
	e.expires = now.Add(qrMenuCacheTTL)
	cache.put(key, e, now)
	qrMenuWrite(w, e)
}

// qrMenuView is the HTML page's data: the menu plus what the guest call form posts (token in the action, table ref).
type qrMenuView struct {
	models.QRMenu
	Token string
	Ref   string
}

var qrMenuZone = time.FixedZone("Asia/Tashkent", 5*60*60)

func qrMenuWrite(w http.ResponseWriter, e qrMenuEntry) {
	w.Header().Set("Content-Type", e.ctype)
	w.Header().Set("Cache-Control", qrMenuMaxAge)
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(e.body)
}

func qrMenuNotFound(w http.ResponseWriter, asJSON bool) {
	qrMenuError(w, asJSON, http.StatusNotFound, "Menyu topilmadi. QR kod eskirgan yoki menyu o'chirilgan bo'lishi mumkin.")
}

func qrMenuError(w http.ResponseWriter, asJSON bool, status int, msg string) {
	w.Header().Set("Cache-Control", "no-store")
	if asJSON {
		writeJSON(w, status, map[string]string{"error": http.StatusText(status), "message": msg})
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.WriteHeader(status)
	_ = qrMenuErrorPage.Execute(w, msg)
}

const qrMenuStyle = `<style>
:root{--bg:#f6f7f9;--card:#fff;--text:#131b26;--muted:#6b7280;--line:#e5e7eb;--accent:#10b981}
@media (prefers-color-scheme:dark){:root{--bg:#09090b;--card:#121215;--text:#f4f4f5;--muted:#a1a1aa;--line:#27272a}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:16px/1.4 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
header{padding:20px 16px 8px;max-width:640px;margin:0 auto}
h1{margin:0;font-size:24px}
.sub{color:var(--muted);font-size:14px;margin-top:4px}
nav{position:sticky;top:0;background:var(--bg);padding:8px 16px;overflow-x:auto;white-space:nowrap;max-width:640px;margin:0 auto;border-bottom:1px solid var(--line)}
nav a{display:inline-block;padding:6px 12px;margin-right:6px;border-radius:999px;background:var(--card);color:var(--text);text-decoration:none;font-size:14px;border:1px solid var(--line)}
main{max-width:640px;margin:0 auto;padding:0 16px 32px}
h2{font-size:18px;margin:24px 0 8px;scroll-margin-top:56px}
ul{list-style:none;margin:0;padding:0;background:var(--card);border-radius:12px;border:1px solid var(--line)}
li{display:flex;justify-content:space-between;gap:12px;padding:12px 14px;border-top:1px solid var(--line)}
li:first-child{border-top:0}
.n{font-weight:500}
.d{color:var(--muted);font-size:13px;margin-top:2px}
.p{white-space:nowrap;font-variant-numeric:tabular-nums;font-weight:600}
.off .n,.off .p{color:var(--muted)}
.off .p{font-weight:500}
.tag{display:inline-block;font-size:12px;color:#b91c1c;background:#fee2e2;border-radius:6px;padding:1px 6px;margin-top:3px}
footer{color:var(--muted);font-size:12px;text-align:center;padding:16px}
.table{display:inline-block;margin-top:8px;padding:4px 12px;border-radius:999px;background:var(--accent);color:#fff;font-weight:700;font-size:15px}
.calls{max-width:640px;margin:0 auto;padding:8px 16px 4px}
.calls form{display:flex;gap:10px;margin:0}
.calls button{flex:1;min-height:56px;border:0;border-radius:12px;background:var(--accent);color:#fff;font:inherit;font-weight:700;font-size:16px;cursor:pointer}
.calls button.alt{background:var(--card);color:var(--text);border:2px solid var(--accent)}
.done{max-width:640px;margin:0 auto;padding:24px 16px;text-align:center}
.done .ok{font-size:48px;line-height:1;color:var(--accent)}
.done a{display:inline-block;margin-top:20px;padding:14px 24px;border-radius:12px;background:var(--card);border:1px solid var(--line);color:var(--text);text-decoration:none;font-weight:600}
</style>`

var qrMenuFuncs = template.FuncMap{
	"price": models.FormatUZS,
	"inc":   func(i int) int { return i + 1 },
}

var qrMenuPage = template.Must(template.New("menu").Funcs(qrMenuFuncs).Parse(`<!doctype html>
<html lang="uz"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="robots" content="noindex">
<title>{{.Title}} — Menyu</title>` + qrMenuStyle + `</head><body>
<header><h1>{{.Title}}</h1><div class="sub">Menyu · narxlar so'mda</div>{{if .Table}}<div class="table">Stol: {{.Table}}</div>{{end}}</header>
{{if .Calls}}<div class="calls"><form method="post" action="{{.Token}}/call"><input type="hidden" name="t" value="{{.Ref}}"><button type="submit" name="kind" value="waiter">Ofitsiantni chaqirish</button><button type="submit" name="kind" value="bill" class="alt">Hisobni so'rash</button></form></div>{{end}}
{{if gt (len .Categories) 1}}<nav>{{range $i, $c := .Categories}}<a href="#c{{inc $i}}">{{$c.Name}}</a>{{end}}</nav>{{end}}
<main>
{{range $i, $c := .Categories}}<h2 id="c{{inc $i}}">{{$c.Name}}</h2><ul>
{{range $c.Items}}<li{{if not .Available}} class="off"{{end}}><div><div class="n">{{.Name}}</div>{{if .Description}}<div class="d">{{.Description}}</div>{{end}}{{if not .Available}}<span class="tag">Hozir yo'q</span>{{end}}</div><div class="p">{{price .PriceUZS}}{{if .Unit}} / {{.Unit}}{{end}}</div></li>
{{end}}</ul>
{{else}}<p class="sub">Menyu hozircha bo'sh.</p>
{{end}}</main>
<footer>{{if .Calls}}Buyurtma berish uchun ofitsiantni chaqiring.{{else}}Buyurtma berish uchun ofitsiantga yoki kassaga murojaat qiling.{{end}}</footer>
</body></html>`))

var qrMenuErrorPage = template.Must(template.New("menuerr").Parse(`<!doctype html>
<html lang="uz"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="robots" content="noindex"><title>Menyu</title>` + qrMenuStyle + `</head><body>
<header><h1>Menyu</h1><div class="sub">{{.}}</div></header>
</body></html>`))
