package license

import (
	"fmt"
	"regexp"
)

// KnownFiscalProviders must match the providers the POS understands.
var KnownFiscalProviders = map[string]bool{"off": true, "mock": true}

var profileID = regexp.MustCompile(`^[A-Za-z0-9\-]{0,40}$`)

// Validate rejects anything the POS would refuse, so a bad profile never reaches a shop.
func (p Profile) Validate() error {
	if !KnownFiscalProviders[p.Fiscal.Provider] {
		return fmt.Errorf("unknown fiscal provider %q", p.Fiscal.Provider)
	}
	if !profileID.MatchString(p.Fiscal.TIN) || !profileID.MatchString(p.Fiscal.CashRegisterID) {
		return fmt.Errorf("tin/cash_register_id: only letters, digits and '-', max 40 chars")
	}
	return nil
}
