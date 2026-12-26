// Command tenantrestore re-imports one tenant backup file (written by the server's daily tenant backup) into
// PostgreSQL under a target shop id, in a single transaction.
//
//	DATABASE_URL=postgres://... tenantrestore --shop NEWSHOP --file 2026-12-18.ndjson.gz
//	DATABASE_URL=postgres://... tenantrestore --shop NEWSHOP --file 2026-12-18.ndjson.gz.age --identity key.txt
//
// A non-empty target shop is refused unless --force (which merges: existing rows are never overwritten).
// Re-running the same restore is a no-op.
package main

import (
	"compress/gzip"
	"context"
	"flag"
	"fmt"
	"io"
	"log"
	"os"
	"strings"
	"time"

	"filippo.io/age"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/tenantbackup"
)

func main() {
	shop := flag.String("shop", "", "target shop id (required)")
	file := flag.String("file", "", "backup file: .ndjson.gz or .ndjson.gz.age (required)")
	identity := flag.String("identity", "", "age identity file (for .age backups)")
	force := flag.Bool("force", false, "import even if the target shop already has rows (merge, never overwrite)")
	dbURL := flag.String("database-url", os.Getenv("DATABASE_URL"), "PostgreSQL URL (default $DATABASE_URL)")
	flag.Parse()
	if *shop == "" || *file == "" || *dbURL == "" {
		flag.Usage()
		os.Exit(2)
	}
	if err := run(*dbURL, *shop, *file, *identity, *force); err != nil {
		log.Fatalf("tenantrestore: %v", err)
	}
}

func run(dbURL, shop, file, identity string, force bool) error {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Hour)
	defer cancel()
	st, err := db.Connect(ctx, dbURL)
	if err != nil {
		return err
	}
	defer st.Close()

	f, err := os.Open(file)
	if err != nil {
		return err
	}
	defer f.Close()
	var src io.Reader = f
	if strings.HasSuffix(file, ".age") {
		if identity == "" {
			return fmt.Errorf("%s is age-encrypted: pass --identity <file>", file)
		}
		idf, err := os.Open(identity)
		if err != nil {
			return err
		}
		defer idf.Close()
		ids, err := age.ParseIdentities(idf)
		if err != nil {
			return fmt.Errorf("identity file: %w", err)
		}
		if src, err = age.Decrypt(f, ids...); err != nil {
			return fmt.Errorf("decrypt: %w", err)
		}
	}
	gz, err := gzip.NewReader(src)
	if err != nil {
		return fmt.Errorf("gzip: %w", err)
	}
	read, inserted, err := tenantbackup.Import(ctx, st.Pool(), gz, shop, force)
	if err != nil {
		return err
	}
	fmt.Printf("restored into shop %q: %d rows read, %d new rows inserted\n", shop, read.Rows(), inserted.Rows())
	for _, t := range tenantbackup.Tables {
		if read.Counts[t.Name] > 0 {
			fmt.Printf("  %-22s read=%d inserted=%d\n", t.Name, read.Counts[t.Name], inserted.Counts[t.Name])
		}
	}
	return nil
}
