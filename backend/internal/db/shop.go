package db

import "context"

// DefaultShop is the shop id of the legacy/owner setup (global SYNC_TOKEN, Telegram bot, JSON-file mode).
const DefaultShop = "default"

type shopKey struct{}

// WithShop returns a context that scopes every Repository call to the given shop.
// An empty id leaves the context unscoped (ShopFrom then reports DefaultShop).
func WithShop(ctx context.Context, id string) context.Context {
	if id == "" {
		return ctx
	}
	return context.WithValue(ctx, shopKey{}, id)
}

// ShopFrom returns the shop id carried by ctx, or DefaultShop when none was set.
func ShopFrom(ctx context.Context) string {
	if id, ok := ctx.Value(shopKey{}).(string); ok && id != "" {
		return id
	}
	return DefaultShop
}
