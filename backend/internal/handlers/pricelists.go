package handlers

import (
	"log"
	"net/http"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Wholesale price lists (module wholesale, models/pricelist.go), read-only for the phone and the web panel:
//   GET /api/v1/price-lists               named lists (Chakana is implicit) + customers assigned to one
//   GET /api/v1/price-lists/{id}/prices   products with an own price / tiers in a list ("chakana" = retail tiers)
// The kassa owns the data: it changes only through the sync events price_list_upsert, product_price_upsert and
// customer_price_list.

func (a *API) priceListStore(w http.ResponseWriter) (db.PriceListStore, bool) {
	if ps, ok := a.Store.(db.PriceListStore); ok {
		return ps, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "price_lists_unsupported"})
	return nil, false
}

func (a *API) handleListPriceLists(w http.ResponseWriter, r *http.Request) {
	ps, ok := a.priceListStore(w)
	if !ok {
		return
	}
	v, err := ps.ListPriceLists(r.Context())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[price-lists] list failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, v)
}

func (a *API) handleListProductPrices(w http.ResponseWriter, r *http.Request) {
	ps, ok := a.priceListStore(w)
	if !ok {
		return
	}
	id := strings.TrimSpace(r.PathValue("id"))
	if id == "" || len(id) > 64 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_price_list"})
		return
	}
	if strings.EqualFold(id, models.RetailPriceListID) {
		id = models.RetailPriceListID
	}
	rows, err := ps.ListProductPrices(r.Context(), id)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[price-lists] prices of %s failed: %v", id, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"price_list_id": id, "prices": rows})
}
