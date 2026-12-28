package main

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"strings"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/adminauth"
	"github.com/Vafoyev/baribr-backend/internal/db"
)

// Vendor admin panel bootstrap: `baribiz-server -create-admin ops@example.uz [-admin-role owner] [-admin-name X]`
// creates the first admin account (DATABASE_URL required). The password comes from ADMIN_BOOTSTRAP_PASSWORD or,
// when that is empty, from the first line of stdin. It must be 12-128 characters. Exit code 0 on success.

const (
	bootstrapMinPassword = 12
	bootstrapMaxPassword = 128
)

func runCreateAdmin(ctx context.Context, store db.Repository, email, role, name string, stdin io.Reader) int {
	st, ok := store.(db.AdminStore)
	if !ok {
		log.Printf("-create-admin: PostgreSQL kerak (DATABASE_URL)")
		return 2
	}
	if err := createAdmin(ctx, st, email, role, name, os.Getenv("ADMIN_BOOTSTRAP_PASSWORD"), stdin); err != nil {
		log.Printf("-create-admin: %v", err)
		return 1
	}
	log.Printf("Admin yaratildi: %s (%s). Birinchi kirishda TOTP (Google Authenticator) yoqiladi.", db.NormalizeAdminEmail(email), role)
	return 0
}

// createAdmin validates the input and inserts the account (argon2id password hash).
func createAdmin(ctx context.Context, st db.AdminStore, email, role, name, envPassword string, stdin io.Reader) error {
	e := db.NormalizeAdminEmail(email)
	if e == "" {
		return errors.New("email noto'g'ri")
	}
	if db.AdminRoleRank(role) == 0 {
		return fmt.Errorf("rol noto'g'ri: %q (owner | support | readonly)", role)
	}
	password := envPassword
	if password == "" {
		if stdin == nil {
			return errors.New("parol berilmadi (ADMIN_BOOTSTRAP_PASSWORD yoki stdin)")
		}
		line, err := bufio.NewReader(stdin).ReadString('\n')
		if err != nil && !errors.Is(err, io.EOF) {
			return fmt.Errorf("stdin: %w", err)
		}
		password = strings.TrimRight(line, "\r\n")
	}
	if n := utf8.RuneCountInString(password); n < bootstrapMinPassword || n > bootstrapMaxPassword {
		return fmt.Errorf("parol %d-%d belgi bo'lishi kerak", bootstrapMinPassword, bootstrapMaxPassword)
	}
	hash, err := accounts.HashPassword(password)
	if err != nil {
		return err
	}
	u, err := st.CreateAdminUser(ctx, db.AdminUser{Email: e, Name: strings.TrimSpace(name), Role: role, PasswordHash: hash})
	if errors.Is(err, db.ErrAdminEmailTaken) {
		return fmt.Errorf("%s allaqachon bor", e)
	}
	if err != nil {
		return err
	}
	return st.AppendAdminAudit(ctx, "system:create-admin", "admin_user.create", "", map[string]any{"admin_id": u.ID, "email": u.Email, "role": u.Role})
}

// adminTOTPBox builds the TOTP secret box from ADMIN_TOTP_KEY (empty: secrets are stored unencrypted, logged).
func adminTOTPBox() *adminauth.SecretBox {
	box, err := adminauth.NewSecretBox(os.Getenv("ADMIN_TOTP_KEY"))
	if err != nil {
		log.Fatalf("ADMIN_TOTP_KEY xato: %v", err)
	}
	if !box.Encrypted() {
		log.Printf("Ogohlantirish: ADMIN_TOTP_KEY berilmagan, admin TOTP sirlari bazada shifrlanmagan saqlanadi")
	}
	return box
}

// splitList parses a comma-separated env value (empty entries dropped).
func splitList(raw string) []string {
	var out []string
	for _, p := range strings.Split(raw, ",") {
		if p = strings.TrimSpace(p); p != "" {
			out = append(out, p)
		}
	}
	return out
}
