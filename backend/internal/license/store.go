package license

import (
	"encoding/json"
	"os"
	"path/filepath"
	"sync"
)

type state struct {
	Trials   []Trial   `json:"trials"`
	Licenses []License `json:"licenses"`
}

// fileStore persists the registry as one JSON file (atomic write via rename). Licensing is a tiny,
// low-write dataset so a file keeps it independent of whichever sync store (Postgres/local) is active.
type fileStore struct {
	mu   sync.Mutex
	path string
	st   state
}

func openFileStore(path string) (*fileStore, error) {
	fs := &fileStore{path: path}
	if path == "" {
		return fs, nil // in-memory
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return nil, err
	}
	raw, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return fs, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(raw, &fs.st); err != nil {
		// never silently start empty over a corrupt registry: that would hand out fresh trials
		return nil, err
	}
	return fs, nil
}

// save must be called with mu held.
func (f *fileStore) save() error {
	if f.path == "" {
		return nil
	}
	raw, err := json.MarshalIndent(f.st, "", "  ")
	if err != nil {
		return err
	}
	tmp := f.path + ".tmp"
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, f.path)
}
