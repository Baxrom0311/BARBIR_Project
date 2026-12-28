package handlers

import (
	"encoding/json"
	"html/template"
	"log"
	"net/http"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Guest calls from a table QR card (cafe module qr_call, docs/superpowers/specs/2026-12-27-cafe-qr-call.md):
//   - POST /menu/{token}/call (public, plain HTML form: t = table ref, kind = waiter|bill) -> confirmation page
//   - GET  /api/v1/cafe/calls       (kassa / phone, authenticated) -> live calls of the shop
//   - POST /api/v1/cafe/calls/ack   (authenticated) {"ids": [...]} -> {"acked": n}

const (
	// qrCallPerIPWindow guest calls per client IP and qrCallWindow (a guest makes 1-2; a hall behind one NAT a few).
	qrCallPerIPWindow = 20
	qrCallWindow      = 10 * time.Minute
	// qrCallMaxForm bounds the form body.
	qrCallMaxForm = 2048
	// qrCallMaxAckBody bounds the ack body.
	qrCallMaxAckBody = 16 << 10
)

type qrCallPageData struct {
	Title   string
	Table   string
	Heading string
	Message string
	Back    string // relative link back to the table's menu ("" = none)
}

// handleQRCall: POST /menu/{token}/call. Accepted only for a live token of a shop with qr_call on and a ref of one of
// its active tables; one call per table and kind per minute (a repeat is folded into the live call and the guest
// still sees the confirmation).
func (a *API) handleQRCall(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Security-Policy", qrMenuCSP)
	w.Header().Set("X-Frame-Options", "DENY")
	w.Header().Set("X-Robots-Tag", "noindex")
	w.Header().Set("Cache-Control", "no-store")
	cache := a.qrMenuCache()
	if !cache.callLimiter.allow(a.clientIP(r)) {
		w.Header().Set("Retry-After", "600")
		qrCallPage(w, http.StatusTooManyRequests, qrCallPageData{Title: "Menyu", Heading: "Juda ko'p so'rov",
			Message: "Birozdan keyin qayta urinib ko'ring yoki ofitsiantga qo'l ko'taring."})
		return
	}
	token := r.PathValue("token")
	r.Body = http.MaxBytesReader(w, r.Body, qrCallMaxForm)
	if err := r.ParseForm(); err != nil {
		qrCallBad(w)
		return
	}
	ref, kind := r.PostForm.Get("t"), r.PostForm.Get("kind")
	if !models.ValidQRMenuToken(token) || !models.ValidQRTableRef(ref) || !models.ValidQRCallKind(kind) {
		qrCallBad(w)
		return
	}
	cs, ok := a.Store.(db.QRCallStore)
	if !ok {
		qrCallGone(w)
		return
	}
	target, found, err := cs.QRCallTarget(r.Context(), token, ref)
	if err != nil {
		log.Printf("[qrcall] lookup failed: %v", err)
		qrCallPage(w, http.StatusServiceUnavailable, qrCallPageData{Title: "Menyu", Heading: "Yuborilmadi",
			Message: "Chaqiruv vaqtincha yuborilmadi. Birozdan keyin qayta urinib ko'ring."})
		return
	}
	if !found || !models.QRCallEnabled(target.Features) {
		qrCallGone(w)
		return
	}
	created, err := cs.CreateQRCall(r.Context(), target, kind, a.clientIP(r), time.Now())
	if err != nil {
		log.Printf("[qrcall] create failed: %v", err)
		qrCallPage(w, http.StatusServiceUnavailable, qrCallPageData{Title: "Menyu", Heading: "Yuborilmadi",
			Message: "Chaqiruv vaqtincha yuborilmadi. Birozdan keyin qayta urinib ko'ring."})
		return
	}
	data := qrCallPageData{
		Title:   "Chaqiruv yuborildi",
		Table:   target.Table.Label,
		Heading: "Chaqiruv yuborildi",
		Back:    "../" + token + "?t=" + ref,
	}
	switch {
	case !created:
		data.Message = "Chaqiruv allaqachon yuborilgan. Ofitsiant tez orada keladi."
	case kind == models.QRCallBill:
		data.Message = "Hisob so'raldi. Ofitsiant hisobni olib keladi."
	default:
		data.Message = "Ofitsiant chaqirildi. Tez orada keladi."
	}
	qrCallPage(w, http.StatusOK, data)
}

func qrCallBad(w http.ResponseWriter) {
	qrCallPage(w, http.StatusBadRequest, qrCallPageData{Title: "Menyu", Heading: "Noto'g'ri so'rov",
		Message: "QR kodni qaytadan skanerlang."})
}

func qrCallGone(w http.ResponseWriter) {
	qrCallPage(w, http.StatusNotFound, qrCallPageData{Title: "Menyu", Heading: "Chaqiruv yuborilmadi",
		Message: "QR kod eskirgan yoki bu xizmat o'chirilgan bo'lishi mumkin. Ofitsiantga qo'l ko'taring."})
}

func qrCallPage(w http.ResponseWriter, status int, d qrCallPageData) {
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	w.WriteHeader(status)
	if err := qrCallTpl.Execute(w, d); err != nil {
		log.Printf("[qrcall] render failed: %v", err)
	}
}

var qrCallTpl = template.Must(template.New("qrcall").Parse(`<!doctype html>
<html lang="uz"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="robots" content="noindex"><title>{{.Title}}</title>` + qrMenuStyle + `</head><body>
<div class="done">{{if eq .Heading "Chaqiruv yuborildi"}}<div class="ok">&#10003;</div>{{end}}<h1>{{.Heading}}</h1>
{{if .Table}}<div class="table">Stol: {{.Table}}</div>{{end}}
<p class="sub">{{.Message}}</p>
{{if .Back}}<a href="{{.Back}}">Menyuga qaytish</a>{{end}}</div>
</body></html>`))

// handleQRCallsList: GET /api/v1/cafe/calls -> models.QRCallsResponse (the shop's live calls, oldest first).
func (a *API) handleQRCallsList(w http.ResponseWriter, r *http.Request) {
	cs, ok := a.Store.(db.QRCallStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "qr_calls_unsupported"})
		return
	}
	now := time.Now()
	calls, err := cs.PendingQRCalls(r.Context(), now)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[qrcall] list failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	writeJSON(w, http.StatusOK, models.QRCallsResponse{Calls: calls, ServerTime: now.UTC().Format(time.RFC3339)})
}

// handleQRCallsAck: POST /api/v1/cafe/calls/ack {"ids": [...]} -> {"acked": n}. Unknown / foreign / already handled
// ids are ignored (idempotent: a kassa retries after a network error).
func (a *API) handleQRCallsAck(w http.ResponseWriter, r *http.Request) {
	cs, ok := a.Store.(db.QRCallStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "qr_calls_unsupported"})
		return
	}
	var req models.QRCallAckRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, qrCallMaxAckBody)).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid json"})
		return
	}
	n, err := cs.AckQRCalls(r.Context(), req.IDs, time.Now())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[qrcall] ack failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]int{"acked": n})
}
