package handlers

import (
	"net/http"
	"os"
	"path"
	"path/filepath"
	"strings"
)

// Built admin panel (admin/dist) served at /admin/ when ADMIN_STATIC_DIR is set: plain static files, and
// index.html for every other path under /admin/ (client-side routes). Not part of the public API (openapi.yaml).

// adminCSP allows only the panel's own scripts and styles; the TOTP QR code is a data: image.
const adminCSP = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; " +
	"connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'"

func (a *API) handleAdminRedirect(w http.ResponseWriter, r *http.Request) {
	http.Redirect(w, r, "/admin/", http.StatusMovedPermanently)
}

func (a *API) handleAdminStatic(w http.ResponseWriter, r *http.Request) {
	root := a.AdminStaticDir
	h := w.Header()
	h.Set("Content-Security-Policy", adminCSP)
	h.Set("X-Frame-Options", "DENY")
	rel := strings.TrimPrefix(path.Clean("/"+strings.TrimPrefix(r.URL.Path, "/admin/")), "/")
	if rel != "" && rel != "." && !strings.HasPrefix(rel, ".") {
		full := filepath.Join(root, filepath.FromSlash(rel))
		// path.Clean above already removed every "..", so full stays inside root.
		if fi, err := os.Stat(full); err == nil && !fi.IsDir() {
			if strings.HasPrefix(rel, "assets/") {
				h.Set("Cache-Control", "public, max-age=31536000, immutable") // hashed file names
			} else {
				h.Set("Cache-Control", "no-cache")
			}
			http.ServeFile(w, r, full)
			return
		}
	}
	index := filepath.Join(root, "index.html")
	if _, err := os.Stat(index); err != nil {
		http.NotFound(w, r)
		return
	}
	h.Set("Cache-Control", "no-cache")
	http.ServeFile(w, r, index)
}
