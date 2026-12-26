// Package version holds the build stamp of the server. The release build overrides Version:
//
//	go build -ldflags "-X github.com/Vafoyev/baribr-backend/internal/version.Version=1.4.2" ./cmd/server
package version

// Version is the server build version (semantic version or git describe). "1.0.0-dev" marks an unstamped build.
var Version = "1.0.0-dev"
