package config

import "testing"

func TestValidateRejectsWeakTokens(t *testing.T) {
	t.Setenv("ALLOW_INSECURE_DEV", "")
	for _, tok := range []string{"", "baribr-dev-token", "short"} {
		if err := (Config{SyncToken: tok}).Validate(); err == nil {
			t.Fatalf("token %q must be rejected", tok)
		}
	}
	if err := (Config{SyncToken: "0123456789abcdef0123"}).Validate(); err != nil {
		t.Fatalf("strong token rejected: %v", err)
	}
	t.Setenv("ALLOW_INSECURE_DEV", "true")
	if err := (Config{SyncToken: ""}).Validate(); err != nil {
		t.Fatalf("ALLOW_INSECURE_DEV must bypass: %v", err)
	}
}
