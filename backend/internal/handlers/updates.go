package handlers

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// handleLatestUpdate returns the newest POS release manifest hosted on this Go server.
// Resolution order:
//  1. `<UpdatesDir>/latest.json` (auto-computes SHA-256 if a local filename is referenced and sha256 is empty)
//  2. Environment variables (`POS_LATEST_VERSION`, `POS_UPDATE_URL`, `POS_UPDATE_SHA256`, `POS_UPDATE_NOTES`, `POS_UPDATE_MANDATORY`)
//  3. 204 No Content when no self-hosted update is published (POS falls back to GitHub Releases).
func (a *API) handleLatestUpdate(w http.ResponseWriter, r *http.Request) {
	if manifest, ok := a.loadUpdateManifest(r); ok {
		writeJSON(w, http.StatusOK, manifest)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (a *API) handleDownloadUpdate(w http.ResponseWriter, r *http.Request) {
	if strings.TrimSpace(a.UpdatesDir) == "" {
		http.Error(w, "updates directory not configured", http.StatusNotFound)
		return
	}
	filename := filepath.Base(strings.TrimSpace(r.PathValue("filename")))
	if filename == "" || filename == "." || filename == ".." || strings.ContainsAny(filename, `/\`) {
		http.Error(w, "invalid filename", http.StatusBadRequest)
		return
	}
	fullPath := filepath.Join(a.UpdatesDir, filename)
	info, err := os.Stat(fullPath)
	if err != nil || info.IsDir() {
		http.Error(w, "update binary not found", http.StatusNotFound)
		return
	}
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	http.ServeFile(w, r, fullPath)
}

func (a *API) loadUpdateManifest(r *http.Request) (models.UpdateManifest, bool) {
	// 1. Check `<UpdatesDir>/latest.json`
	if strings.TrimSpace(a.UpdatesDir) != "" {
		manifestPath := filepath.Join(a.UpdatesDir, "latest.json")
		if raw, err := os.ReadFile(manifestPath); err == nil && len(raw) > 0 {
			var m models.UpdateManifest
			if err := json.Unmarshal(raw, &m); err == nil && strings.TrimSpace(m.Version) != "" {
				// Allow relative filename like "BariBiz.exe" to expand to this server's download URL
				if m.DownloadURL != "" && !strings.HasPrefix(m.DownloadURL, "http://") && !strings.HasPrefix(m.DownloadURL, "https://") {
					fileName := filepath.Base(m.DownloadURL)
					if m.SHA256 == "" {
						if digest, err := fileSHA256(filepath.Join(a.UpdatesDir, fileName)); err == nil {
							m.SHA256 = digest
						}
					}
					m.DownloadURL = a.effectiveBaseURL(r) + "/api/v1/updates/download/" + fileName
				}
				if m.DownloadURL != "" {
					return m, true
				}
			}
		}
	}

	// 2. Environment variable override for quick VPS release push
	ver := strings.TrimSpace(os.Getenv("POS_LATEST_VERSION"))
	dl := strings.TrimSpace(os.Getenv("POS_UPDATE_URL"))
	if ver != "" && dl != "" {
		return models.UpdateManifest{
			Version:     ver,
			DownloadURL: dl,
			SHA256:      strings.TrimSpace(os.Getenv("POS_UPDATE_SHA256")),
			Signature:   strings.TrimSpace(os.Getenv("POS_UPDATE_SIGNATURE")),
			Changelog:   strings.TrimSpace(os.Getenv("POS_UPDATE_NOTES")),
			Mandatory:   strings.EqualFold(strings.TrimSpace(os.Getenv("POS_UPDATE_MANDATORY")), "true"),
		}, true
	}

	return models.UpdateManifest{}, false
}

func fileSHA256(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "", err
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}
