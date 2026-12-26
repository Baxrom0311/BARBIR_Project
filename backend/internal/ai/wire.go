package ai

import (
	"encoding/json"
	"strconv"
	"strings"
)

// flexNum accepts a JSON number, a numeric string ("12 500", "2,5") or null.
type flexNum struct {
	v   float64
	set bool
}

func (f *flexNum) UnmarshalJSON(b []byte) error {
	s := strings.TrimSpace(string(b))
	if s == "null" || s == "" {
		return nil
	}
	if s[0] == '"' {
		var str string
		if err := json.Unmarshal(b, &str); err != nil {
			return nil
		}
		s = strings.NewReplacer(" ", "", " ", "", ",", ".").Replace(str)
		if s == "" {
			return nil
		}
	}
	v, err := strconv.ParseFloat(s, 64)
	if err != nil {
		return nil // unreadable value behaves like null (flagged later)
	}
	f.v, f.set = v, true
	return nil
}

func (f flexNum) ptr() *float64 {
	if !f.set {
		return nil
	}
	v := f.v
	return &v
}

type wireItem struct {
	Name           string  `json:"name"`
	Qty            flexNum `json:"qty"`
	Unit           string  `json:"unit"`
	UnitPrice      flexNum `json:"unit_price"`
	Total          flexNum `json:"total"`
	UnitConfidence flexNum `json:"unit_confidence"`
}

type wireReceipt struct {
	DocType    string     `json:"doc_type"`
	Supplier   string     `json:"supplier"`
	Date       string     `json:"date"`
	Currency   string     `json:"currency"`
	Items      []wireItem `json:"items"`
	Discount   flexNum    `json:"discount"`
	Total      flexNum    `json:"total"`
	Confidence flexNum    `json:"confidence"`
	Unclear    []string   `json:"unclear"`
}

func (w wireReceipt) toRaw() RawReceipt {
	r := RawReceipt{DocType: w.DocType, Supplier: w.Supplier, Date: w.Date, Currency: w.Currency,
		Discount: w.Discount.ptr(), Total: w.Total.ptr(), Confidence: w.Confidence.ptr(), Unclear: w.Unclear}
	for _, it := range w.Items {
		r.Items = append(r.Items, RawItem{Name: it.Name, Qty: it.Qty.ptr(), Unit: it.Unit,
			UnitPrice: it.UnitPrice.ptr(), Total: it.Total.ptr(), UnitConfidence: it.UnitConfidence.ptr()})
	}
	return r
}
