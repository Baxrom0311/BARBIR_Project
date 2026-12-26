// licensetool generates the Ed25519 keypair used to sign Bari Biz! licenses.
//
//	go run ./cmd/licensetool genkey
//
// Put LICENSE_SIGNING_KEY on the server ONLY. The public key is compiled into the POS (desktop/src/license.rs).
package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"fmt"
	"os"
)

func main() {
	if len(os.Args) < 2 || os.Args[1] != "genkey" {
		fmt.Fprintln(os.Stderr, "usage: licensetool genkey")
		os.Exit(2)
	}
	seed := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(seed); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	pub := ed25519.NewKeyFromSeed(seed).Public().(ed25519.PublicKey)
	fmt.Println("LICENSE_SIGNING_KEY=" + base64.StdEncoding.EncodeToString(seed) + "   # SECRET: server env only")
	fmt.Println("PUBLIC_KEY_B64=" + base64.StdEncoding.EncodeToString(pub) + "   # embed into the POS app")
}
