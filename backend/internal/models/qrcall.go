package models

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"sort"
	"strings"
	"time"
)

// Per-table QR + guest calls (cafe module qr_call, docs/superpowers/specs/2026-12-27-cafe-qr-call.md).
//
// A table card carries /menu/{token}?t={ref}. The ref is NOT stored anywhere: both the kassa and the server derive it
// from the shop's QR menu token and the table id (UUID v7) as the first 10 hex characters of
// sha256("qrt1:" + token + ":" + table_id). Guessing a ref of a shop means guessing 40 bits (the table ids never leave
// the kassa / waiter phones), and "Yangi havola" (a new token) changes every ref, so old table cards die with the old
// menu card.

// QRTableRefLen is the length of a table ref (lowercase hex).
const QRTableRefLen = 10

// Guest call kinds.
const (
	QRCallWaiter = "waiter" // "Ofitsiantni chaqirish"
	QRCallBill   = "bill"   // "Hisobni so'rash"
)

// QRCallTTL: a call nobody acknowledged disappears after this long (the guest has been served or left).
const QRCallTTL = 15 * time.Minute

// QRCallCooldown: one call per table and kind in this window (a second tap / page refresh is not a new call).
const QRCallCooldown = 60 * time.Second

// QRCallMaxPending bounds the live calls one shop can hold (abuse guard; a busy hall has a few dozen tables).
const QRCallMaxPending = 200

// QRCallMaxAck bounds the ids of one ack request.
const QRCallMaxAck = 100

// QRTableRef derives the opaque ref of a table for a menu token (see the package comment above).
func QRTableRef(token, tableID string) string {
	sum := sha256.Sum256([]byte("qrt1:" + strings.TrimSpace(token) + ":" + strings.TrimSpace(tableID)))
	return hex.EncodeToString(sum[:])[:QRTableRefLen]
}

// ValidQRTableRef reports whether s has the shape of a table ref (10 lowercase hex characters).
func ValidQRTableRef(s string) bool {
	if len(s) != QRTableRefLen {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f') {
			return false
		}
	}
	return true
}

// ValidQRCallKind reports whether kind is "waiter" or "bill".
func ValidQRCallKind(kind string) bool {
	return kind == QRCallWaiter || kind == QRCallBill
}

// QRCallEnabled reports whether a stored feature profile accepts guest calls: the QR menu is on (cafe / fast-food +
// qr_menu) AND the qr_call switch.
func QRCallEnabled(features json.RawMessage) bool {
	if !QRMenuEnabled(features) {
		return false
	}
	var probe struct {
		QRCall bool `json:"qr_call"`
	}
	return json.Unmarshal(features, &probe) == nil && probe.QRCall
}

// QRTable is one cafe table as the server knows it (the cafe_config entity kind "table").
type QRTable struct {
	ID     string
	Label  string
	Active bool
}

// ParseQRTable reads the data of a table entity ({"id","label","zone","seats","sort_order","is_active"}); key = id.
// ok = false for unreadable data or an empty label.
func ParseQRTable(key string, data json.RawMessage) (QRTable, bool) {
	var d struct {
		Label    string `json:"label"`
		IsActive *bool  `json:"is_active"`
	}
	if len(data) == 0 || json.Unmarshal(data, &d) != nil {
		return QRTable{}, false
	}
	label := clipRunes(strings.TrimSpace(d.Label), 60)
	if label == "" || strings.TrimSpace(key) == "" {
		return QRTable{}, false
	}
	return QRTable{ID: strings.TrimSpace(key), Label: label, Active: d.IsActive == nil || *d.IsActive}, true
}

// FindQRTable returns the ACTIVE table whose ref (for token) is ref. Inactive (removed) tables never match.
func FindQRTable(token string, tables []QRTable, ref string) (QRTable, bool) {
	if !ValidQRTableRef(ref) {
		return QRTable{}, false
	}
	for _, t := range tables {
		if t.Active && QRTableRef(token, t.ID) == ref {
			return t, true
		}
	}
	return QRTable{}, false
}

// QRCallTarget is what a guest call needs: the shop behind a token, its profile and the table behind a ref.
type QRCallTarget struct {
	ShopID   string
	Token    string
	Features json.RawMessage
	Table    QRTable
}

// QRCall is one guest call as the kassa / waiter phone sees it (GET /api/v1/cafe/calls).
type QRCall struct {
	ID         string `json:"id"`
	TableRef   string `json:"table_ref"`
	TableLabel string `json:"table_label"`
	// Kind is "waiter" or "bill".
	Kind      string `json:"kind"`
	CreatedAt string `json:"created_at"` // RFC 3339 UTC
}

// QRCallsResponse is the body of GET /api/v1/cafe/calls.
type QRCallsResponse struct {
	Calls []QRCall `json:"calls"`
	// ServerTime lets a client with a wrong clock age the calls correctly.
	ServerTime string `json:"server_time"`
}

// QRCallAckRequest is the body of POST /api/v1/cafe/calls/ack.
type QRCallAckRequest struct {
	IDs []string `json:"ids"`
}

// CleanQRCallIDs trims, drops empty / overlong ids and duplicates, and caps the list at QRCallMaxAck.
func CleanQRCallIDs(ids []string) []string {
	seen := make(map[string]bool, len(ids))
	out := make([]string, 0, len(ids))
	for _, id := range ids {
		id = strings.TrimSpace(id)
		if id == "" || len(id) > 64 || seen[id] {
			continue
		}
		seen[id] = true
		out = append(out, id)
		if len(out) >= QRCallMaxAck {
			break
		}
	}
	return out
}

// QRCallRow is a stored call (the in-memory store keeps these; PostgreSQL has the qr_calls table).
type QRCallRow struct {
	ShopID    string
	Call      QRCall
	Created   time.Time
	Acked     bool
	CreatedBy string // client IP (abuse investigation only; never returned)
}

// QRCallLive reports whether a stored call is still shown: not acknowledged and younger than QRCallTTL.
func QRCallLive(r QRCallRow, now time.Time) bool {
	return !r.Acked && now.Sub(r.Created) < QRCallTTL
}

// QRCallBlocked reports whether a new call (shop, table ref, kind) must be folded into an existing one: a call of
// the same table and kind was made within QRCallCooldown, or one is still live. Also true when the shop already holds
// QRCallMaxPending live calls.
func QRCallBlocked(rows []QRCallRow, shop, ref, kind string, now time.Time) bool {
	live := 0
	for _, r := range rows {
		if r.ShopID != shop {
			continue
		}
		if QRCallLive(r, now) {
			live++
		}
		if r.Call.TableRef == ref && r.Call.Kind == kind && (now.Sub(r.Created) < QRCallCooldown || QRCallLive(r, now)) {
			return true
		}
	}
	return live >= QRCallMaxPending
}

// LiveQRCalls returns the live calls of shop, oldest first.
func LiveQRCalls(rows []QRCallRow, shop string, now time.Time) []QRCall {
	out := []QRCall{}
	idx := make([]int, 0)
	for i, r := range rows {
		if r.ShopID == shop && QRCallLive(r, now) {
			idx = append(idx, i)
		}
	}
	sort.SliceStable(idx, func(a, b int) bool { return rows[idx[a]].Created.Before(rows[idx[b]].Created) })
	for _, i := range idx {
		out = append(out, rows[i].Call)
	}
	return out
}
