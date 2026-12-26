package tenantbackup

import "encoding/json"

// withImportDefaults fills the columns that older exports do not contain and that are NOT NULL in the current
// schema (jsonb_populate_record would insert NULL for a missing key): products.unit (migration 014: weighed
// products are 'kg'), shifts.cash_diff_reason, staff.phone and staff.max_discount_pct. Keys already present
// are never changed. Unknown tables and non-object rows are returned as they are.
func withImportDefaults(table string, row json.RawMessage) json.RawMessage {
	switch table {
	case "products", "shifts", "staff":
	default:
		return row
	}
	var m map[string]json.RawMessage
	if err := json.Unmarshal(row, &m); err != nil || m == nil {
		return row
	}
	set := func(key string, val json.RawMessage) {
		if cur, ok := m[key]; !ok || string(cur) == "null" {
			m[key] = val
		}
	}
	switch table {
	case "products":
		unit := json.RawMessage(`"dona"`)
		if string(m["is_weighed"]) == "true" {
			unit = json.RawMessage(`"kg"`)
		}
		set("unit", unit)
	case "shifts":
		set("cash_diff_reason", json.RawMessage(`""`))
	case "staff":
		set("phone", json.RawMessage(`""`))
		set("max_discount_pct", json.RawMessage(`0`))
	}
	out, err := json.Marshal(m)
	if err != nil {
		return row
	}
	return out
}
