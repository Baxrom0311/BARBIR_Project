package db

import (
	"context"
	"errors"
)

// DefaultShop is the shop id of the original single-shop setup. It is never a fallback: a request reaches it only
// when it presents the global SYNC_TOKEN (resolved explicitly in handlers.resolveToken), and background jobs that
// serve the owner (Telegram bot, heartbeat alerts) name it explicitly with WithShop.
const DefaultShop = "default"

// ErrShopContextMissing is returned by every shop-scoped Store method called with a context that carries no shop
// (a handler or background job forgot WithShop). Fail closed: no query runs, nothing is read from or written to
// any shop. Handlers answer it as 500 {"error":"shop_context_missing"}.
var ErrShopContextMissing = errors.New("shop_context_missing")

type shopKey struct{}

// WithShop returns a context that scopes every Repository call to the given shop.
// An empty id leaves the context unscoped: shop-scoped calls then fail with ErrShopContextMissing.
func WithShop(ctx context.Context, id string) context.Context {
	if id == "" {
		return ctx
	}
	return context.WithValue(ctx, shopKey{}, id)
}

// ShopFrom returns the shop id carried by ctx, or "" when none was set. It never falls back to DefaultShop.
func ShopFrom(ctx context.Context) string {
	if id, ok := ctx.Value(shopKey{}).(string); ok && id != "" {
		return id
	}
	return ""
}

// HasShop reports whether ctx carries a shop id.
func HasShop(ctx context.Context) bool { return ShopFrom(ctx) != "" }

// RequireShop returns the shop id carried by ctx, or ErrShopContextMissing.
func RequireShop(ctx context.Context) (string, error) {
	if id := ShopFrom(ctx); id != "" {
		return id, nil
	}
	return "", ErrShopContextMissing
}

// requireShop is the guard every shop-scoped Store entry point runs before touching the database.
func requireShop(ctx context.Context) error {
	_, err := RequireShop(ctx)
	return err
}
