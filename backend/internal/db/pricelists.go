package db

import (
	"context"
	"encoding/json"
	"errors"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// PriceListStore is the read side of the wholesale price lists (models/pricelist.go, migration 039). Writes go
// through the sync events price_list_upsert, product_price_upsert and customer_price_list (the kassa owns them).
// PostgreSQL only: the single-shop local store relays those events verbatim and answers 501 here.
type PriceListStore interface {
	// ListPriceLists returns the shop's named lists (not deleted, sort order) and the customers assigned to one.
	ListPriceLists(ctx context.Context) (models.PriceListsView, error)
	// ListProductPrices returns the products with an own price or tiers in list id ("chakana" = retail tiers).
	ListProductPrices(ctx context.Context, listID string) ([]models.ProductPriceView, error)
}

var _ PriceListStore = (*Store)(nil)

// stampOr is the row's updated_at: its own stamp, else the event's, else now.
func stampOr(updatedAt, eventAt string) string {
	if updatedAt != "" {
		return updatedAt
	}
	if eventAt != "" {
		return eventAt
	}
	return utcNowISO()
}

// lwwStored reads the stored updated_at of a row (FOR UPDATE) and reports whether the incoming stamp wins.
func lwwStored(ctx context.Context, tx pgx.Tx, incoming, query string, args ...any) (bool, error) {
	var stored string
	err := tx.QueryRow(ctx, query, args...).Scan(&stored)
	if errors.Is(err, pgx.ErrNoRows) {
		return true, nil
	}
	if err != nil {
		return false, err
	}
	return models.FeaturesNewer(incoming, stored), nil
}

// putPriceList stores a list, last writer wins by updated_at. False = a newer version is stored.
func putPriceList(ctx context.Context, tx pgx.Tx, shop string, p models.PriceList, deviceID, eventAt string) (bool, error) {
	won, err := lwwStored(ctx, tx, p.UpdatedAt,
		`SELECT updated_at FROM price_lists WHERE shop_id = $1 AND id = $2 FOR UPDATE`, shop, p.ID)
	if err != nil || !won {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO price_lists (shop_id, id, name, sort_order, deleted, updated_at, updated_by)
		VALUES ($1, $2, $3, $4, $5, $6, $7)
		ON CONFLICT (shop_id, id) DO UPDATE SET name = EXCLUDED.name, sort_order = EXCLUDED.sort_order,
			deleted = EXCLUDED.deleted, updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by
	`, shop, p.ID, p.Name, p.SortOrder, p.Deleted, stampOr(p.UpdatedAt, eventAt), deviceID)
	return err == nil, err
}

// putProductPrice stores one product's price in one list, last writer wins by updated_at.
func putProductPrice(ctx context.Context, tx pgx.Tx, shop string, p models.ProductPrice, deviceID, eventAt string) (bool, error) {
	won, err := lwwStored(ctx, tx, p.UpdatedAt,
		`SELECT updated_at FROM product_prices WHERE shop_id = $1 AND product_id = $2 AND price_list_id = $3 FOR UPDATE`,
		shop, p.ProductID, p.PriceListID)
	if err != nil || !won {
		return false, err
	}
	tiers := p.Tiers
	if tiers == nil {
		tiers = []models.PriceTier{}
	}
	raw, err := json.Marshal(tiers)
	if err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO product_prices (shop_id, product_id, price_list_id, price, tiers, updated_at, updated_by)
		VALUES ($1, $2, $3, $4, $5::jsonb, $6, $7)
		ON CONFLICT (shop_id, product_id, price_list_id) DO UPDATE SET price = EXCLUDED.price, tiers = EXCLUDED.tiers,
			updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by
	`, shop, p.ProductID, p.PriceListID, p.Price, string(raw), stampOr(p.UpdatedAt, eventAt), deviceID)
	return err == nil, err
}

// putCustomerPriceList stores a customer's list, last writer wins by updated_at.
func putCustomerPriceList(ctx context.Context, tx pgx.Tx, shop string, c models.CustomerPriceList, deviceID, eventAt string) (bool, error) {
	won, err := lwwStored(ctx, tx, c.UpdatedAt,
		`SELECT updated_at FROM customer_price_lists WHERE shop_id = $1 AND customer_id = $2 FOR UPDATE`, shop, c.CustomerID)
	if err != nil || !won {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO customer_price_lists (shop_id, customer_id, customer_name, phone, price_list_id, updated_at, updated_by)
		VALUES ($1, $2, $3, $4, $5, $6, $7)
		ON CONFLICT (shop_id, customer_id) DO UPDATE SET customer_name = EXCLUDED.customer_name, phone = EXCLUDED.phone,
			price_list_id = EXCLUDED.price_list_id, updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by
	`, shop, c.CustomerID, c.CustomerName, c.Phone, c.PriceListID, stampOr(c.UpdatedAt, eventAt), deviceID)
	return err == nil, err
}

// applyWholesaleEvent projects a price_list_upsert / product_price_upsert / customer_price_list event. A malformed
// payload is rejected; false = a newer version of the row is stored (not relayed).
func applyWholesaleEvent(ctx context.Context, tx pgx.Tx, shop, deviceID string, ev models.OutboxEvent) (bool, error) {
	switch ev.EventType {
	case "price_list_upsert":
		p, err := models.ParsePriceList(ev.Payload)
		if err != nil {
			return false, reject("malformed payload: %v", err)
		}
		return putPriceList(ctx, tx, shop, p, deviceID, ev.CreatedAt)
	case "product_price_upsert":
		p, err := models.ParseProductPrice(ev.Payload)
		if err != nil {
			return false, reject("malformed payload: %v", err)
		}
		return putProductPrice(ctx, tx, shop, p, deviceID, ev.CreatedAt)
	default:
		c, err := models.ParseCustomerPriceList(ev.Payload)
		if err != nil {
			return false, reject("malformed payload: %v", err)
		}
		return putCustomerPriceList(ctx, tx, shop, c, deviceID, ev.CreatedAt)
	}
}

// clipText cuts s to at most n runes (snapshot texts of a sale).
func clipText(s string, n int) string {
	r := []rune(s)
	if len(r) <= n {
		return s
	}
	return string(r[:n])
}

// ListPriceLists implements PriceListStore.
func (s *Store) ListPriceLists(ctx context.Context) (models.PriceListsView, error) {
	out := models.PriceListsView{Lists: []models.PriceListView{}, Customers: []models.CustomerPriceList{}}
	if err := requireShop(ctx); err != nil {
		return out, err
	}
	shop := ShopFrom(ctx)
	rows, err := s.pool.Query(ctx, `
		SELECT l.id, l.name, l.sort_order, l.updated_at,
			(SELECT COUNT(*) FROM product_prices pp
			  WHERE pp.shop_id = l.shop_id AND pp.price_list_id = l.id
			    AND (pp.price IS NOT NULL OR jsonb_array_length(pp.tiers) > 0))
		FROM price_lists l
		WHERE l.shop_id = $1 AND NOT l.deleted
		ORDER BY l.sort_order, lower(l.name), l.id
	`, shop)
	if err != nil {
		return out, err
	}
	for rows.Next() {
		var v models.PriceListView
		if err := rows.Scan(&v.ID, &v.Name, &v.SortOrder, &v.UpdatedAt, &v.Products); err != nil {
			rows.Close()
			return out, err
		}
		out.Lists = append(out.Lists, v)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return out, err
	}
	crows, err := s.pool.Query(ctx, `
		SELECT customer_id, customer_name, phone, price_list_id, updated_at
		FROM customer_price_lists
		WHERE shop_id = $1 AND price_list_id <> ''
		ORDER BY lower(customer_name), customer_id
		LIMIT 1000
	`, shop)
	if err != nil {
		return out, err
	}
	defer crows.Close()
	for crows.Next() {
		var c models.CustomerPriceList
		if err := crows.Scan(&c.CustomerID, &c.CustomerName, &c.Phone, &c.PriceListID, &c.UpdatedAt); err != nil {
			return out, err
		}
		out.Customers = append(out.Customers, c)
	}
	return out, crows.Err()
}

// ListProductPrices implements PriceListStore.
func (s *Store) ListProductPrices(ctx context.Context, listID string) ([]models.ProductPriceView, error) {
	out := []models.ProductPriceView{}
	if err := requireShop(ctx); err != nil {
		return out, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT pp.product_id, COALESCE(p.name, ''), COALESCE(p.barcode, ''), COALESCE(p.unit, ''),
			COALESCE(p.sale_price, 0), pp.price, pp.tiers::text, pp.updated_at
		FROM product_prices pp
		LEFT JOIN products p ON p.shop_id = pp.shop_id AND p.id = pp.product_id
		WHERE pp.shop_id = $1 AND pp.price_list_id = $2
		  AND (pp.price IS NOT NULL OR jsonb_array_length(pp.tiers) > 0)
		ORDER BY lower(COALESCE(p.name, '')), pp.product_id
		LIMIT 5000
	`, ShopFrom(ctx), listID)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	for rows.Next() {
		var v models.ProductPriceView
		var tiers string
		if err := rows.Scan(&v.ProductID, &v.ProductName, &v.Barcode, &v.Unit, &v.SalePrice, &v.Price, &tiers, &v.UpdatedAt); err != nil {
			return out, err
		}
		v.Tiers = []models.PriceTier{}
		if tiers != "" {
			if err := json.Unmarshal([]byte(tiers), &v.Tiers); err != nil {
				return out, err
			}
		}
		out = append(out, v)
	}
	return out, rows.Err()
}
