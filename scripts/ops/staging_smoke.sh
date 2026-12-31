#!/usr/bin/env bash
# Staging smoke test for the Row-Level Security rollout (docs/ops/RLS-ROLLOUT.md step 4, docs/ops/STAGING.md).
#
# Runs ON the server host against the staging server and exercises the step-4 checklist end to end with two fresh
# throwaway shops: signup, kassa push (product, shift, sale), phone reads, sync pull, cross-shop isolation (reads and
# a hostile push that reuses the other shop's ids), the owner website API, the public QR menu + waiter call,
# device-code onboarding, vendor admin (fleet, tenants), /metrics, and the staging journal (42501 errors).
#
# Usage (on the host, as root so the env file and the journal are readable):
#   sudo bash -c 'set -a; . /etc/baribiz-staging.env; set +a; BASE=http://127.0.0.1:8081 bash scripts/ops/staging_smoke.sh'
#
# Environment:
#   BASE                 server URL (default http://127.0.0.1:8081). Must contain ':8081' unless SMOKE_ALLOW_ANY=1.
#   LICENSE_ADMIN_TOKEN  vendor admin checks (fleet, tenants, cleanup); missing -> SKIP.
#   METRICS_TOKEN        /metrics check; missing -> tries loopback without a token.
#   SYNC_TOKEN           optional: the legacy default shop must not see the smoke shops' products.
#   WEB_ALLOWED_ORIGINS  Origin header for the website API (first entry); SMOKE_WEB_ORIGIN overrides.
#   SMOKE_CLEANUP=1      at the end, request tenant deletion of both shops (purge needs the 30-day window).
#   SMOKE_UNIT           systemd unit whose journal is scanned (default baribiz-staging); SMOKE_UNIT=none skips.
#   SMOKE_ALLOW_ANY=1    allow a BASE without ':8081' (never point this at production).
#
# Output: one line per check, `PASS <name>` / `FAIL <name>: <reason>` / `SKIP <name>: <reason>`, plus INFO lines.
# Exit 1 when any check failed. Secrets (tokens, passwords, cookies) are never printed.
# Rate limits: public signup allows 5 per client IP per hour, and every run makes 2 signups, so at most two runs per
# hour from the same host.
# Dependencies: bash, curl, python3 (standard library only, run with -I).
set -euo pipefail

BASE="${BASE:-http://127.0.0.1:8081}"
BASE="${BASE%/}"
export BASE

if [[ "$BASE" != *":8081"* && "${SMOKE_ALLOW_ANY:-}" != "1" ]]; then
  echo "refusing to run: BASE=$BASE does not contain ':8081' (staging). Set SMOKE_ALLOW_ANY=1 to override;" \
    "never run this against production." >&2
  exit 2
fi

for bin in curl python3; do
  if ! command -v "$bin" >/dev/null 2>&1; then
    echo "missing dependency: $bin" >&2
    exit 2
  fi
done

if ! curl -fsS --max-time 10 -o /dev/null "$BASE/health"; then
  echo "FAIL health: $BASE/health is not answering 2xx" >&2
  exit 1
fi

export SMOKE_STARTED_AT="${SMOKE_STARTED_AT:-$(date +%s)}"  # epoch seconds, for journalctl --since @N

exec python3 -I - <<'PY'
import hashlib
import json
import os
import re
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from datetime import datetime, timedelta, timezone

BASE = os.environ["BASE"]
STARTED_AT = os.environ.get("SMOKE_STARTED_AT", "")
ADMIN_TOKEN = os.environ.get("LICENSE_ADMIN_TOKEN", "").strip()
METRICS_TOKEN = os.environ.get("METRICS_TOKEN", "").strip()
SYNC_TOKEN = os.environ.get("SYNC_TOKEN", "").strip()
UNIT = os.environ.get("SMOKE_UNIT", "baribiz-staging").strip()
CLEANUP = os.environ.get("SMOKE_CLEANUP", "") == "1"
_origins = [o.strip() for o in os.environ.get("WEB_ALLOWED_ORIGINS", "").split(",") if o.strip()]
WEB_ORIGIN = os.environ.get("SMOKE_WEB_ORIGIN", "").strip() or (_origins[0] if _origins else "https://baribiz.uz")

SECRETS = [s for s in (ADMIN_TOKEN, METRICS_TOKEN, SYNC_TOKEN) if s]
COUNTS = {"PASS": 0, "FAIL": 0, "SKIP": 0}


def redact(text):
    text = str(text)
    for s in SECRETS:
        if s and len(s) >= 6:
            text = text.replace(s, "***")
    return text


def out(line):
    print(redact(line), flush=True)


def PASS(name):
    COUNTS["PASS"] += 1
    out(f"PASS {name}")


def FAIL(name, why):
    COUNTS["FAIL"] += 1
    out(f"FAIL {name}: {why}")


def SKIP(name, why):
    COUNTS["SKIP"] += 1
    out(f"SKIP {name}: {why}")


def INFO(msg):
    out(f"INFO {msg}")


def check(name, ok, why):
    if ok:
        PASS(name)
    else:
        FAIL(name, why)
    return bool(ok)


def secret(value):
    """Remember a value that must never be printed."""
    if value:
        SECRETS.append(value)
    return value


def now_iso(offset_s=0.0):
    t = datetime.now(timezone.utc) + timedelta(seconds=offset_s)
    return t.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def uuid7():
    ms = int(time.time() * 1000) & ((1 << 48) - 1)
    rnd = int.from_bytes(os.urandom(10), "big")
    rand_a = (rnd >> 62) & 0xFFF
    rand_b = rnd & ((1 << 62) - 1)
    return str(uuid.UUID(int=(ms << 80) | (0x7 << 76) | (rand_a << 64) | (0b10 << 62) | rand_b))


class Resp:
    def __init__(self, status, headers, raw, err=""):
        self.status = status
        self.headers = headers
        self.raw = raw or b""
        self.err = err
        self.json = None
        try:
            self.json = json.loads(self.raw.decode("utf-8")) if self.raw else None
        except (ValueError, UnicodeDecodeError):
            self.json = None

    def text(self):
        return self.raw.decode("utf-8", "replace")

    def why(self):
        """Short, secret-free description of an unexpected answer."""
        if self.status == 0:
            return f"no answer ({self.err})"
        detail = ""
        if isinstance(self.json, dict):
            detail = str(self.json.get("error") or self.json.get("detail") or "")[:80]
        elif self.raw:
            detail = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", self.text()))[:80].strip()
        if self.status == 429:
            detail = f"rate limited, Retry-After {self.headers.get('Retry-After', '?')}s"
        return f"HTTP {self.status} {detail}".strip()

    def cookie(self, name):
        get_all = getattr(self.headers, "get_all", None)
        for raw in (get_all("Set-Cookie") if get_all else None) or []:
            first = raw.split(";", 1)[0]
            k, _, v = first.partition("=")
            if k.strip() == name and v.strip():
                return v.strip()
        return ""


_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def http(method, path, token=None, body=None, form=None, headers=None, cookie=None, timeout=30):
    h = {"Accept": "application/json", "User-Agent": "baribiz-staging-smoke/1"}
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        h["Content-Type"] = "application/json"
    elif form is not None:
        data = urllib.parse.urlencode(form).encode("utf-8")
        h["Content-Type"] = "application/x-www-form-urlencoded"
    if token:
        h["Authorization"] = "Bearer " + token
    if cookie:
        h["Cookie"] = cookie
    h.update(headers or {})
    req = urllib.request.Request(BASE + path, data=data, method=method, headers=h)
    try:
        with _opener.open(req, timeout=timeout) as r:
            return Resp(r.status, r.headers, r.read())
    except urllib.error.HTTPError as e:
        try:
            raw = e.read()
        except Exception:  # noqa: BLE001
            raw = b""
        return Resp(e.code, e.headers, raw)
    except Exception as e:  # noqa: BLE001
        return Resp(0, {}, b"", type(e).__name__ + ": " + redact(str(e))[:100])


def ids_of(items, key="id"):
    return {str(x.get(key)) for x in items or [] if isinstance(x, dict)}


def jget(resp, key, default=None):
    return resp.json.get(key, default) if isinstance(resp.json, dict) else default


# ---------------------------------------------------------------------------------------------------------------
TS = datetime.now(timezone.utc).strftime("%Y%m%d%H%M%S")
RUN = secrets.token_hex(3)
INFO(f"staging smoke run {TS}-{RUN} against {BASE} (web origin {WEB_ORIGIN})")

r = http("GET", "/health")
check("health", r.status == 200 and jget(r, "status") == "ok", r.why())


def signup(label):
    """Public signup (POST /api/v1/auth/signup). Returns a dict or None."""
    for _ in range(2):
        phone = "+99890" + "".join(secrets.choice("0123456789") for _ in range(7))
        password = secret("Sm0ke-" + secrets.token_urlsafe(18))
        dev = f"smoke-{label.lower()}1-{secrets.token_hex(4)}"
        store = f"smoke-{TS}-{label}"
        r = http("POST", "/api/v1/auth/signup", body={
            "phone": phone, "password": password, "store_name": store,
            "device_id": dev, "device_name": f"Smoke kassa {label}", "kind": "pos",
        })
        if r.status == 409:
            continue  # phone_taken: try another random number
        shops = jget(r, "shops") or []
        if r.status != 200 or not shops or not shops[0].get("shop_id") or not shops[0].get("sync_token"):
            FAIL(f"signup-{label}", r.why())
            return None
        PASS(f"signup-{label}")
        return {"label": label, "phone": phone, "password": password, "store": store, "dev": dev,
                "shop": shops[0]["shop_id"], "token": secret(shops[0]["sync_token"])}
    FAIL(f"signup-{label}", "phone_taken twice")
    return None


A = signup("A")
time.sleep(1)
B = signup("B")
if not A or not B:
    out(f"SUMMARY pass={COUNTS['PASS']} fail={COUNTS['FAIL']} skip={COUNTS['SKIP']} (aborted: signup failed)")
    sys.exit(1)
check("signup-distinct-shops", A["shop"] != B["shop"], "both signups returned the same shop id")
INFO(f"shop A={A['shop']} ({A['phone']}), shop B={B['shop']} ({B['phone']})")


def push(shop, events, dev=None):
    dev = dev or shop["dev"]
    return http("POST", "/api/v1/sync/push", token=shop["token"], headers={"X-Device-ID": dev},
                body={"device_id": dev, "events": events})


def event(etype, entity_id, payload, created_at=None):
    return {"id": uuid7(), "event_type": etype, "entity_id": entity_id, "payload": payload,
            "created_at": created_at or now_iso()}


def pull(shop, dev):
    return http("GET", "/api/v1/sync/pull?cursor=0&limit=500", token=shop["token"], headers={"X-Device-ID": dev})


# --- 2. Shop A: kassa pushes a product, a shift and a sale ------------------------------------------------------
t0 = now_iso()
pid = uuid7()
barcode = "29" + "".join(secrets.choice("0123456789") for _ in range(11))
pname = f"Smoke cola {TS}"
product = {
    "id": pid, "name": pname, "barcode": barcode, "pack_barcode": None, "category": "Ichimliklar",
    "pack_qty": 12, "stock_qty": 0, "min_stock_qty": 0, "cost_price": 4000, "sale_price": 6000,
    "pack_sale_price": None, "is_marked": False, "is_active": True, "sku": "", "is_weighed": False, "unit": "dona",
    "created_at": t0, "updated_at": t0,
}
shift_id = uuid7()
shift_open = {
    "id": shift_id, "shift_number": 1, "cashier_name": "Smoke", "opened_at": t0, "closed_at": None,
    "opening_cash": 0, "expected_cash": 0, "actual_cash": None, "cash_diff": None, "total_cash_sales": 0,
    "total_card_sales": 0, "total_debt_sales": 0, "total_refunds": 0, "total_sales_count": 0, "net_profit": 0,
    "status": "open", "staff_id": "", "closed_by": "", "close_kind": "normal", "counted": True,
    "handover_status": "none", "handover_cash": None,
}
sale_id = uuid7()
t1 = now_iso(0.5)
sale = {
    "id": sale_id, "receipt_number": 1, "shift_id": shift_id, "cashier_name": "Smoke", "payment_method": "cash",
    "customer_name": "", "subtotal_uzs": 12000, "discount_uzs": 0, "total_uzs": 12000, "paid_uzs": 12000,
    "change_uzs": 0, "cash_uzs": 12000, "card_uzs": 0, "debt_uzs": 0, "total_cost_uzs": 8000,
    "net_profit_uzs": 4000, "is_refund": False, "created_at": t1,
    "items": [{
        "id": uuid7(), "sale_id": sale_id, "product_id": pid, "product_name": pname, "barcode": barcode,
        "sold_as_pack": False, "pack_qty": 12, "input_qty": 2, "base_qty": 2, "unit_price": 6000, "unit_cost": 4000,
        "line_total": 12000, "line_profit": 4000, "marking_code": None,
    }],
}
t2 = now_iso(1.0)
shift_close = dict(shift_open, closed_at=t2, expected_cash=12000, actual_cash=12000, cash_diff=0,
                   total_cash_sales=12000, total_sales_count=1, net_profit=4000, status="closed", closed_by="Smoke")
a_events = [
    event("product_upsert", pid, product, t0),
    event("shift_open", shift_id, shift_open, t0),
    event("sale", sale_id, sale, t1),
    event("shift_close", shift_id, shift_close, t2),
]
a_event_ids = [e["id"] for e in a_events]
r = push(A, a_events)
accepted = set(jget(r, "accepted_ids") or [])
rejected = jget(r, "rejected_ids") or []
check("A-push-accepted", r.status == 200 and set(a_event_ids) <= accepted and not rejected,
      r.why() if r.status != 200 else f"accepted {len(accepted & set(a_event_ids))}/4, rejected {len(rejected)}")


def today(shop, token=None):
    return http("GET", "/api/v1/dashboard/today", token=token or shop["token"])


def products(shop, token=None):
    r = http("GET", "/api/v1/products?limit=2000", token=token or shop["token"])
    return r, (r.json if isinstance(r.json, list) else [])


# --- 2b. Shop A reads it back (phone endpoints) ------------------------------------------------------------------
r = today(A)
a_today = r.json if isinstance(r.json, dict) else {}
check("A-dashboard-today", r.status == 200 and a_today.get("sales_count", 0) >= 1
      and a_today.get("revenue_uzs", 0) >= 12000, r.why() if r.status != 200 else f"got {a_today}")

r, a_products = products(A)
a_prod = next((p for p in a_products if p.get("id") == pid), None)
check("A-products-list", r.status == 200 and a_prod is not None and a_prod.get("name") == pname,
      r.why() if r.status != 200 else "smoke product missing from GET /api/v1/products")

r = http("GET", "/api/v1/shifts", token=A["token"])
check("A-shifts-list", r.status == 200 and shift_id in ids_of(jget(r, "shifts")),
      r.why() if r.status != 200 else "smoke shift missing from GET /api/v1/shifts")
r = http("GET", f"/api/v1/shifts/{shift_id}", token=A["token"])
a_shift = r.json if isinstance(r.json, dict) else {}
check("A-shift-detail", r.status == 200 and a_shift.get("id") == shift_id, r.why())

r = http("GET", "/api/v1/dashboard/debts", token=A["token"])
check("A-dashboard-debts", r.status == 200 and isinstance(r.json, dict), r.why())

dev_a2 = f"smoke-a2-{secrets.token_hex(4)}"
r = pull(A, dev_a2)
pulled = ids_of(jget(r, "events"), "event_id")
missing = [e["event_type"] for e in a_events if e["id"] not in pulled]
check("A-pull-second-device", r.status == 200 and not missing,
      r.why() if r.status != 200 else f"events missing from the pull: {missing}")

# --- 3. Isolation: shop B sees none of A -------------------------------------------------------------------------
r = today(B)
b_today = r.json if isinstance(r.json, dict) else {}
check("B-dashboard-zero", r.status == 200 and b_today.get("sales_count", -1) == 0
      and b_today.get("revenue_uzs", -1) == 0, r.why() if r.status != 200 else f"got {b_today}")

r, b_products = products(B)
leak = [p for p in b_products if p.get("id") == pid or p.get("barcode") == barcode]
check("B-products-isolated", r.status == 200 and not leak,
      r.why() if r.status != 200 else f"{len(leak)} of shop A's products visible to B")

r = http("GET", "/api/v1/shifts", token=B["token"])
check("B-shifts-isolated", r.status == 200 and shift_id not in ids_of(jget(r, "shifts")),
      r.why() if r.status != 200 else "shop A's shift visible to B")
r = http("GET", f"/api/v1/shifts/{shift_id}", token=B["token"])
check("B-shift-detail-404", r.status in (403, 404), f"expected 404, {r.why()}")

dev_b2 = f"smoke-b2-{secrets.token_hex(4)}"
r = pull(B, dev_b2)
b_pulled = jget(r, "events") or []
a_ids = {pid, sale_id, shift_id}
leak = [e for e in b_pulled if e.get("event_id") in a_event_ids or e.get("entity_id") in a_ids]
check("B-pull-isolated", r.status == 200 and not leak,
      r.why() if r.status != 200 else f"{len(leak)} of shop A's events in B's pull")

if SYNC_TOKEN:
    r = http("GET", "/api/v1/products?limit=2000", token=SYNC_TOKEN)
    items = r.json if isinstance(r.json, list) else []
    check("default-shop-isolated", r.status == 200 and not [p for p in items if p.get("id") == pid],
          r.why() if r.status != 200 else "shop A's product visible to the legacy SYNC_TOKEN shop")
else:
    SKIP("default-shop-isolated", "SYNC_TOKEN not set")

# --- 3b. Hostile push: B reuses A's ids; A must not change --------------------------------------------------------
t3 = now_iso(2.0)
hijack_product = dict(product, name="HIJACK smoke", sale_price=1, cost_price=1, updated_at=t3)
hijack_sale = dict(sale, total_uzs=1, subtotal_uzs=1, paid_uzs=1, cash_uzs=1, total_cost_uzs=0, net_profit_uzs=1,
                   created_at=t3, items=[dict(sale["items"][0], id=uuid7(), base_qty=999, input_qty=999,
                                              line_total=1, line_profit=1)])
hijack_shift = dict(shift_close, actual_cash=1, cash_diff=-11999, closed_at=t3)
r = push(B, [event("product_upsert", pid, hijack_product, t3), event("sale", sale_id, hijack_sale, t3),
             event("shift_close", shift_id, hijack_shift, t3)])
check("B-hostile-push-answered", r.status == 200, r.why())

r, a_products2 = products(A)
a_prod2 = next((p for p in a_products2 if p.get("id") == pid), None)
unchanged = (a_prod is not None and a_prod2 is not None and a_prod2.get("name") == pname
             and a_prod2.get("sale_price") == 6000 and a_prod2.get("stock_qty") == a_prod.get("stock_qty"))


def pick(p):
    return {k: p.get(k) for k in ("name", "sale_price", "stock_qty")} if p else None


check("A-product-unchanged-after-B-push", r.status == 200 and unchanged,
      r.why() if r.status != 200 else f"before {pick(a_prod)} after {pick(a_prod2)}")
r = today(A)
a_today2 = r.json if isinstance(r.json, dict) else {}
check("A-dashboard-unchanged-after-B-push", r.status == 200 and a_today2.get("sales_count") == a_today.get("sales_count")
      and a_today2.get("revenue_uzs") == a_today.get("revenue_uzs"),
      r.why() if r.status != 200 else f"before {a_today} after {a_today2}")
r = http("GET", f"/api/v1/shifts/{shift_id}", token=A["token"])
a_shift2 = r.json if isinstance(r.json, dict) else {}
check("A-shift-unchanged-after-B-push", r.status == 200 and a_shift2.get("actual_cash") == a_shift.get("actual_cash"),
      r.why() if r.status != 200 else f"actual_cash before {a_shift.get('actual_cash')} after {a_shift2.get('actual_cash')}")

# --- 3c. Phone login (POST /api/v1/auth/login) returns A's shop and a working token -------------------------------
r = http("POST", "/api/v1/auth/login", body={"phone": A["phone"], "password": A["password"],
                                             "device_id": f"smoke-phone-{secrets.token_hex(4)}",
                                             "device_name": "Smoke phone", "kind": "phone"})
shops = jget(r, "shops") or []
if r.status == 200 and len(shops) == 1 and shops[0].get("shop_id") == A["shop"] and shops[0].get("sync_token"):
    tok = secret(shops[0]["sync_token"])
    r2 = today(A, token=tok)
    check("A-phone-login", r2.status == 200 and (jget(r2, "sales_count") or 0) >= 1,
          r2.why() if r2.status != 200 else "the login token does not see shop A's sale")
else:
    FAIL("A-phone-login", r.why() if r.status != 200 else f"unexpected shops list ({len(shops)} shops)")

# --- 4. Owner website API (cookie session) ------------------------------------------------------------------------
WEB_HDR = {"Origin": WEB_ORIGIN}


def web_login(shop):
    r = http("POST", "/api/v1/web/auth/login", headers=WEB_HDR,
             body={"phone": shop["phone"], "password": shop["password"]})
    c = r.cookie("bz_web")
    shops = {s.get("shop_id") for s in jget(r, "shops") or []}
    if r.status != 200 or not c:
        FAIL(f"web-login-{shop['label']}", r.why() if r.status != 200 else "no bz_web cookie in the answer")
        return None
    secret(c)
    check(f"web-login-{shop['label']}", shops == {shop["shop"]}, f"shops in the login answer: {len(shops)}")
    return "bz_web=" + c


ca = web_login(A)
cb = web_login(B)
pa = f"/api/v1/web/shops/{A['shop']}"
if ca:
    r = http("GET", "/api/v1/web/me", cookie=ca)
    me_shops = ids_of(jget(r, "shops"), "shop_id")
    check("web-A-me", r.status == 200 and A["shop"] in me_shops and B["shop"] not in me_shops, r.why())
    r = http("GET", pa + "/products", cookie=ca)
    check("web-A-products", r.status == 200 and pid in ids_of(jget(r, "products")),
          r.why() if r.status != 200 else "smoke product missing")
    r = http("GET", pa + "/sales", cookie=ca)
    check("web-A-sales", r.status == 200 and sale_id in ids_of(jget(r, "sales")),
          r.why() if r.status != 200 else "smoke sale missing")
    r = http("GET", pa + f"/sales/{sale_id}", cookie=ca)
    check("web-A-sale-detail", r.status == 200 and jget(r, "total_uzs") == 12000,
          r.why() if r.status != 200 else f"total_uzs {jget(r, 'total_uzs')}")
    r = http("GET", pa + "/dashboard", cookie=ca)
    check("web-A-dashboard", r.status == 200 and (jget(r, "receipts") or 0) >= 1,
          r.why() if r.status != 200 else f"receipts {jget(r, 'receipts')}")
    r = http("GET", pa + "/shifts", cookie=ca)
    check("web-A-shifts", r.status == 200 and shift_id in ids_of(jget(r, "shifts")),
          r.why() if r.status != 200 else "smoke shift missing")
else:
    for n in ("me", "products", "sales", "sale-detail", "dashboard", "shifts"):
        SKIP(f"web-A-{n}", "no website session for A")
if cb:
    for n, path in (("products", "/products"), ("sale", f"/sales/{sale_id}"), ("dashboard", "/dashboard"),
                    ("shifts", "/shifts")):
        r = http("GET", pa + path, cookie=cb)
        check(f"web-B-denied-A-{n}", r.status in (403, 404), f"expected 403/404, {r.why()}")
    r = http("GET", f"/api/v1/web/shops/{B['shop']}/dashboard", cookie=cb)
    check("web-B-own-dashboard-clean", r.status == 200 and (jget(r, "revenue") or 0) < 12000,
          r.why() if r.status != 200 else f"B's revenue {jget(r, 'revenue')} includes shop A's sale")
else:
    SKIP("web-B-denied", "no website session for B")

# --- 5. Public QR menu + waiter call ------------------------------------------------------------------------------
qr_ok = False
r = http("PUT", "/api/v1/shop/features", token=A["token"], headers={"X-Device-ID": A["dev"]},
         body={"business_type": "cafe", "qr_menu": True, "qr_call": True})
if r.status != 200:
    SKIP("qr-menu", f"could not enable cafe + qr_menu for shop A ({r.why()})")
else:
    PASS("A-features-cafe-qr")
    qr_token = secrets.token_urlsafe(24)
    table_id = uuid7()
    tq = now_iso()
    qr_title = f"Smoke menu {TS}"
    cfg_menu = {"kind": "qr_menu", "key": "menu", "updated_at": tq,
                "data": {"token": qr_token, "title": qr_title, "rotated_at": tq}}
    cfg_table = {"kind": "table", "key": table_id, "updated_at": tq,
                 "data": {"id": table_id, "label": "S1", "zone": "", "seats": 2, "sort_order": 1, "is_active": True}}
    evs = [event("cafe_config", "qr_menu:menu", cfg_menu, tq), event("cafe_config", "table:" + table_id, cfg_table, tq)]
    r = push(A, evs)
    acc = set(jget(r, "accepted_ids") or [])
    if not check("A-push-qr-config", r.status == 200 and {e["id"] for e in evs} <= acc,
                 r.why() if r.status != 200 else f"rejected {jget(r, 'rejected_ids')}"):
        SKIP("qr-menu", "QR config not accepted")
    else:
        r = http("GET", f"/menu/{qr_token}", headers={"Accept": "text/html"})
        check("qr-menu-html", r.status == 200 and qr_title in r.text(), r.why())
        ref = hashlib.sha256(f"qrt1:{qr_token}:{table_id}".encode()).hexdigest()[:10]
        r = http("GET", f"/menu/{qr_token}.json?t={ref}")
        qr_ok = check("qr-menu-table", r.status == 200 and jget(r, "table") == "S1" and jget(r, "calls") is True,
                      r.why() if r.status != 200 else f"table={jget(r, 'table')} calls={jget(r, 'calls')}")
        r = http("POST", f"/menu/{qr_token}/call", form={"t": ref, "kind": "waiter"}, headers={"Accept": "text/html"})
        check("qr-call-post", r.status == 200, r.why())
        r = http("GET", "/api/v1/cafe/calls", token=A["token"])
        mine = [c for c in jget(r, "calls") or [] if c.get("table_ref") == ref and c.get("kind") == "waiter"]
        check("qr-call-reaches-kassa", r.status == 200 and len(mine) >= 1,
              r.why() if r.status != 200 else "the waiter call is not in GET /api/v1/cafe/calls")
        r = http("GET", "/api/v1/cafe/calls", token=B["token"])
        check("qr-call-isolated-B", r.status == 200 and not [c for c in jget(r, "calls") or []
                                                              if c.get("table_ref") == ref],
              r.why() if r.status != 200 else "shop A's call visible to B")
        if mine:
            r = http("POST", "/api/v1/cafe/calls/ack", token=A["token"], body={"ids": [mine[0]["id"]]})
            check("qr-call-ack", r.status == 200 and jget(r, "acked") == 1, r.why())
        # B claims A's menu token: must be rejected (tokens are unique across shops).
        steal = dict(cfg_menu, updated_at=now_iso(1), data={"token": qr_token, "title": "HIJACK", "rotated_at": now_iso(1)})
        ev = event("cafe_config", "qr_menu:menu", steal)
        r = push(B, [ev])
        check("B-cannot-take-A-qr-token", r.status == 200 and ev["id"] in (jget(r, "rejected_ids") or []),
              r.why() if r.status != 200 else "B's qr_menu event with A's token was accepted")

# --- 6. Device-code onboarding ------------------------------------------------------------------------------------
fp = {k: hashlib.sha256(secrets.token_bytes(16)).hexdigest() for k in ("machine_guid", "bios", "cpu")}
dc_dev = f"smoke-dc-{secrets.token_hex(6)}"
r = http("POST", "/api/v1/device/codes", body={"device_id": dc_dev, "device_name": "Smoke kassa", "fingerprint": fp})
device_code = secret(jget(r, "device_code") or "")
user_code = jget(r, "user_code") or ""
if not check("device-code-start", r.status == 200 and device_code and user_code, r.why()):
    SKIP("device-code-poll", "no code")
else:
    poll = {"device_code": device_code, "device_id": dc_dev, "fingerprint": fp}
    r = http("POST", "/api/v1/device/token", body=poll)
    check("device-code-poll-pending", r.status == 200 and jget(r, "status") == "pending",
          r.why() if r.status != 200 else f"status {jget(r, 'status')}")
    if ca:
        r = http("GET", "/api/v1/web/device-codes?" + urllib.parse.urlencode({"code": user_code}), cookie=ca)
        check("device-code-web-info", r.status == 200 and A["shop"] in ids_of(jget(r, "shops"), "shop_id"), r.why())
        r = http("POST", "/api/v1/web/device-codes/approve", cookie=ca, headers=WEB_HDR,
                 body={"code": user_code, "shop_id": A["shop"], "business_type": "cafe", "plan": "bepul"})
        if check("device-code-web-approve", r.status == 200 and jget(r, "shop_id") == A["shop"], r.why()):
            time.sleep(1)
            r = http("POST", "/api/v1/device/token", body=poll)
            tok = secret(jget(r, "sync_token") or "")
            if check("device-code-poll-approved", r.status == 200 and jget(r, "status") == "approved"
                     and jget(r, "shop_id") == A["shop"] and tok,
                     r.why() if r.status != 200 else f"status {jget(r, 'status')}"):
                r2 = today(A, token=tok)
                check("device-code-token-sees-A", r2.status == 200 and (jget(r2, "sales_count") or 0) >= 1,
                      r2.why() if r2.status != 200 else "the onboarded kassa token does not see shop A's sale")
    else:
        SKIP("device-code-web-approve", "no website session for A")

# --- 7. Vendor admin ----------------------------------------------------------------------------------------------
if ADMIN_TOKEN:
    r = http("GET", "/api/v1/admin/fleet", token=ADMIN_TOKEN)
    fleet = ids_of(jget(r, "shops"), "shop_id")
    check("admin-fleet-lists-both", r.status == 200 and {A["shop"], B["shop"]} <= fleet,
          r.why() if r.status != 200 else f"missing {sorted({A['shop'], B['shop']} - fleet)}")
    for s in (A, B):
        r = http("GET", "/api/v1/admin/tenants?" + urllib.parse.urlencode({"q": s["shop"]}), token=ADMIN_TOKEN)
        check(f"admin-tenants-lists-{s['label']}", r.status == 200 and s["shop"] in ids_of(jget(r, "tenants"), "shop_id"),
              r.why() if r.status != 200 else "shop missing from /api/v1/admin/tenants")
    r = http("GET", "/api/v1/admin/alerts", token=ADMIN_TOKEN)
    check("admin-alerts", r.status == 200, r.why())
else:
    SKIP("admin", "LICENSE_ADMIN_TOKEN not set")

# --- 8. Metrics ---------------------------------------------------------------------------------------------------
r = http("GET", "/metrics", token=METRICS_TOKEN or None, headers={"Accept": "text/plain"})
if r.status == 200:
    check("metrics", "baribiz_build_info" in r.text(), "200 but no baribiz_build_info")
    m = re.search(r'^baribiz_sync_events_total\{outcome="failed"\}\s+(\S+)', r.text(), re.M)
    if m:
        INFO(f"baribiz_sync_events_total{{outcome=\"failed\"}} = {m.group(1)} (since the last restart)")
elif not METRICS_TOKEN:
    SKIP("metrics", f"METRICS_TOKEN not set and loopback access refused ({r.why()})")
else:
    FAIL("metrics", r.why())

# --- 9. Logout, journal, cleanup ----------------------------------------------------------------------------------
for c in (ca, cb):
    if c:
        http("POST", "/api/v1/web/auth/logout", cookie=c, headers=WEB_HDR, body={})

if UNIT and UNIT != "none":
    try:
        mode = subprocess.run(["journalctl", "-u", UNIT, "-b", "--no-pager", "-q", "-o", "cat", "-g", "RLS:"],
                              capture_output=True, text=True, timeout=30)
        lines = [l for l in mode.stdout.splitlines() if "RLS:" in l]
        if lines:
            INFO("server " + lines[-1].strip()[:200])
        j = subprocess.run(["journalctl", "-u", UNIT, "--since", "@" + STARTED_AT, "--no-pager", "-q", "-o", "cat"],
                           capture_output=True, text=True, timeout=30)
        if j.returncode != 0 and not j.stdout:
            SKIP("journal-rls-errors", f"journalctl failed ({j.stderr.strip()[:100]})")
        else:
            pat = re.compile(r"42501|row-level security|shop_context_missing|without shop context|sync processing failed"
                             r"|ProcessSyncBatch .* failed|\[sync\] pull .* failed")
            bad = [l for l in j.stdout.splitlines() if pat.search(l)]
            check("journal-rls-errors", not bad, f"{len(bad)} matching line(s), first: {bad[0][:160] if bad else ''}")
    except (OSError, subprocess.SubprocessError) as e:
        SKIP("journal-rls-errors", f"journalctl unavailable ({type(e).__name__})")
else:
    SKIP("journal-rls-errors", "SMOKE_UNIT=none")

if CLEANUP and ADMIN_TOKEN:
    for s in (A, B):
        r = http("POST", f"/api/v1/admin/tenants/{s['shop']}/deletion", token=ADMIN_TOKEN,
                 body={"reason": f"staging smoke {TS} cleanup"})
        check(f"cleanup-deletion-{s['label']}", r.status == 200, r.why())
        r = http("POST", f"/api/v1/admin/tenants/{s['shop']}/purge", token=ADMIN_TOKEN,
                 body={"confirm": s["shop"], "reason": f"staging smoke {TS} cleanup"})
        if r.status == 200:
            INFO(f"purged {s['shop']}")
        else:
            INFO(f"purge of {s['shop']} not possible yet ({r.why()}); it can be purged after the 30-day window")
elif CLEANUP:
    INFO("SMOKE_CLEANUP=1 but LICENSE_ADMIN_TOKEN not set: nothing cleaned")
INFO(f"smoke shops (staging only, safe to leave): A={A['shop']} B={B['shop']}")

out(f"SUMMARY pass={COUNTS['PASS']} fail={COUNTS['FAIL']} skip={COUNTS['SKIP']}")
sys.exit(1 if COUNTS["FAIL"] else 0)
PY
