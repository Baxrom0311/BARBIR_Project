//! AI assistant for the owner: builds a compact snapshot of the shop, asks the server (`/api/v1/ai/assistant`)
//! and returns a reply plus proposed actions. Nothing is executed until the owner confirms an action; each
//! action is re-validated here against the local database before it is applied.

use crate::db::products::{ProductFilter, UpsertProductInput};
use crate::db::Database;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const CONSENT: &str = "ai-v1";
const MAX_CONTEXT_PRODUCTS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantError {
    NoCredentials,
    Offline,
    Disabled,
    PlanRequired,
    RateLimited,
    DailyLimit,
    Busy,
    /// HTTP 402 / the provider says the AI account has no balance.
    NoBalance,
    /// HTTP 402 `subscription_required`: the shop's subscription lapsed (cloud features stop, selling goes on).
    SubscriptionRequired,
    /// HTTP 401, or 403 that is not the plan check: the AI key is wrong.
    BadKey,
    Timeout,
    Server(u16),
}

impl AssistantError {
    pub fn user_message(&self) -> String {
        match self {
            Self::NoCredentials => "Litsenziya faollashtirilmagan.".into(),
            Self::Offline => "Internet yo'q yoki server javob bermayapti.".into(),
            Self::Disabled => "AI yordamchi serverda yoqilmagan.".into(),
            Self::PlanRequired => "Bu imkoniyat joriy tarifda mavjud emas.".into(),
            Self::RateLimited => "AI hozir band, birozdan so'ng urining.".into(),
            Self::DailyLimit => "Bugungi so'rovlar limiti tugadi. Ertaga davom eting.".into(),
            Self::Busy => "AI hozir band. Birozdan keyin qayta urinib ko'ring.".into(),
            Self::NoBalance => "AI hisobida mablag' qolmagan.".into(),
            Self::SubscriptionRequired => crate::license::CLOUD_LIMITED_MSG.into(),
            Self::BadKey => "AI kaliti noto'g'ri, egasi yangilashi kerak.".into(),
            Self::Timeout => "AI javob bermadi.".into(),
            Self::Server(c) => format!("Server xatosi ({c}). Keyinroq qayta urinib ko'ring."),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub id: String,
    pub tool: String,
    pub args: Value,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub text: String,
    pub actions: Vec<Action>,
}

#[derive(Deserialize)]
struct WireAction {
    #[serde(default)]
    id: String,
    #[serde(default)]
    tool: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    summary: String,
}

#[derive(Deserialize)]
struct WireReply {
    #[serde(default)]
    reply: String,
    #[serde(default)]
    actions: Vec<WireAction>,
}

fn error_code(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body).ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
}

/// Maps a non-200 answer of the assistant endpoint to the reason the owner reads (pure, no I/O).
pub fn classify_failure(status: u16, body: &str) -> AssistantError {
    let code = error_code(body).unwrap_or_default();
    let low = body.to_lowercase();
    // The server's own error codes win over the bare status (ai_key_invalid arrives as 502).
    match code.as_str() {
        "ai_balance_empty" => return AssistantError::NoBalance,
        "ai_key_invalid" => return AssistantError::BadKey,
        "ai_rate_limited" => return AssistantError::RateLimited,
        "ai_timeout" => return AssistantError::Timeout,
        "subscription_required" => return AssistantError::SubscriptionRequired,
        _ => {}
    }
    match status {
        402 => AssistantError::NoBalance,
        401 => AssistantError::BadKey,
        403 if code == "plan_required" => AssistantError::PlanRequired,
        403 => AssistantError::BadKey,
        429 if code == "assistant_daily_limit" => AssistantError::DailyLimit,
        429 => AssistantError::RateLimited,
        503 if code == "assistant_disabled" => AssistantError::Disabled,
        503 => AssistantError::Busy,
        504 => AssistantError::Timeout,
        _ if low.contains("insufficient") => AssistantError::NoBalance,
        c => AssistantError::Server(c),
    }
}

/// A snapshot of today and of the products that matter most (out of stock, low, then the rest).
pub fn build_context(db: &Database) -> Value {
    let shop = db.get_setting("store_name").ok().flatten().unwrap_or_default();
    let today = db.get_period_analytics(0).ok();
    let sold = db.sold_units_last_30_days().unwrap_or_default();
    let mut products = db.search_products("", ProductFilter::All, None, 500).unwrap_or_default();
    let rank = |p: &crate::db::products::Product| {
        if p.stock_qty <= 0 {
            0
        } else if p.stock_qty <= p.min_stock_qty {
            1
        } else {
            2
        }
    };
    products.sort_by_key(|p| (rank(p), std::cmp::Reverse(sold.get(&p.id).copied().unwrap_or(0))));
    let items: Vec<Value> = products
        .iter()
        .take(MAX_CONTEXT_PRODUCTS)
        .map(|p| {
            let sold_30d = sold.get(&p.id).copied().unwrap_or(0);
            let status = match (rank(p), sold_30d) {
                (0, _) => "out",
                (1, _) => "low",
                (_, 0) => "dead",
                _ => "normal",
            };
            json!({
                "id": p.id, "name": p.name, "barcode": p.barcode,
                "stock_text": crate::db::format_stock_packs(p.stock_qty, p.pack_qty),
                "sale_price": p.sale_price, "cost_price": p.cost_price,
                "sold_30d": sold_30d, "status": status,
            })
        })
        .collect();
    json!({
        "now": chrono::Utc::now().to_rfc3339(),
        "shop_name": shop,
        "today": {
            "sales_total": today.as_ref().map_or(0, |t| t.revenue_uzs),
            "sales_count": today.as_ref().map_or(0, |t| t.sales_count),
            "cash": today.as_ref().map_or(0, |t| t.cash_uzs),
            "card": today.as_ref().map_or(0, |t| t.card_uzs),
            "debt": today.as_ref().map_or(0, |t| t.debt_uzs),
        },
        "products": items,
    })
}

/// `history`: (role, text) pairs, the last one from the user. Only the newest 20 are sent.
pub async fn ask(
    db: &Database,
    client: &reqwest::Client,
    local_server_ready: bool,
    history: &[(String, String)],
) -> Result<Reply, AssistantError> {
    let token = db.effective_sync_token();
    if token.is_empty() {
        return Err(AssistantError::NoCredentials);
    }
    let base = crate::sync::worker::cloud_base_url_with(db, local_server_ready);
    if base.is_empty() {
        return Err(AssistantError::Offline);
    }
    let device_id = db.get_setting("device_id").ok().flatten().unwrap_or_else(|| "pos-terminal-1".to_string());
    let start = history.len().saturating_sub(20);
    let messages: Vec<Value> = history[start..]
        .iter()
        .map(|(role, text)| json!({ "role": role, "content": text.chars().take(2000).collect::<String>() }))
        .collect();
    let body = json!({ "consent": CONSENT, "messages": messages, "context": build_context(db) });
    let resp = crate::sync::worker::identity(db, client.post(format!("{base}/api/v1/ai/assistant")), &device_id, &token)
        .timeout(Duration::from_secs(60))
        .json(&body)
        .send()
        .await
        .map_err(|_| AssistantError::Offline)?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    match status {
        200 => {
            let wire: WireReply = serde_json::from_str(&text).map_err(|_| AssistantError::Server(200))?;
            Ok(Reply {
                text: wire.reply,
                actions: wire
                    .actions
                    .into_iter()
                    .map(|a| Action { id: a.id, tool: a.tool, args: a.args, summary: a.summary })
                    .collect(),
            })
        }
        c => Err(classify_failure(c, &text)),
    }
}

/// What the confirmation card shows (board O13): a title, "label / value" lines (kind 1 red, 2 green) and a note.
/// Built from the local database, so the numbers are the shop's real ones, not the model's words.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionPreview {
    pub title: String,
    pub lines: Vec<(String, String, i32)>,
    pub note: String,
}

pub fn describe_action(db: &Database, action: &Action) -> ActionPreview {
    let fallback = ActionPreview { title: action.summary.clone(), lines: Vec::new(), note: String::new() };
    let Some(product) = action
        .args
        .get("product_id")
        .and_then(Value::as_str)
        .and_then(|pid| db.get_product_by_id(pid).ok())
    else {
        return fallback;
    };
    let uzs = |v: i64| format!("{} so'm", crate::db::format_uzs(v));
    match action.tool.as_str() {
        "set_sale_price" => {
            let Some(new_price) = int_arg(&action.args, "new_price_uzs").filter(|p| *p > 0) else { return fallback };
            let (old_profit, new_profit) = (product.sale_price - product.cost_price, new_price - product.cost_price);
            ActionPreview {
                title: format!("Narxni o'zgartirish \u{b7} {}", product.name),
                lines: vec![
                    ("Sotuv narxi".into(), format!("{} \u{2192} {}", crate::db::format_uzs(product.sale_price), uzs(new_price)), 0),
                    (
                        "Foyda (1 dona)".into(),
                        format!("{} \u{2192} {}", crate::db::format_uzs(old_profit), crate::db::format_uzs(new_profit)),
                        if new_profit >= old_profit { 2 } else { 1 },
                    ),
                ],
                note: "Hamma kassalarga sinxron orqali yetib boradi.".into(),
            }
        }
        "record_intake" => {
            let (Some(units), Some(cost)) = (int_arg(&action.args, "units").filter(|u| *u > 0), int_arg(&action.args, "unit_cost_uzs").filter(|c| *c >= 0)) else {
                return fallback;
            };
            ActionPreview {
                title: format!("Kirim yozish \u{b7} {}", product.name),
                lines: vec![
                    ("Soni".into(), format!("{units} dona"), 0),
                    ("Tannarx (1 dona)".into(), uzs(cost), 0),
                    ("Jami".into(), uzs(cost.saturating_mul(units)), 0),
                ],
                note: format!("Ombor qoldig'i: {} \u{2192} {} dona.", product.stock_qty, product.stock_qty + units),
            }
        }
        "record_writeoff" => {
            let Some(units) = int_arg(&action.args, "units").filter(|u| *u > 0) else { return fallback };
            let reason = action.args.get("reason").and_then(Value::as_str).unwrap_or("").trim().to_string();
            ActionPreview {
                title: format!("Hisobdan chiqarish \u{b7} {}", product.name),
                lines: vec![
                    ("Soni".into(), format!("{units} dona"), 0),
                    ("Sabab".into(), if reason.is_empty() { "ko'rsatilmagan".into() } else { reason }, 0),
                    ("Ketadigan summa (tannarx)".into(), uzs(product.cost_price.saturating_mul(units)), 1),
                ],
                note: format!("Ombor qoldig'i: {} \u{2192} {} dona.", product.stock_qty, (product.stock_qty - units).max(0)),
            }
        }
        _ => fallback,
    }
}

fn int_arg(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_i64)
}

/// Applies a confirmed action. Re-checks everything against the local database; returns an Uzbek result line.
pub fn apply_action(db: &Database, action: &Action, actor: &str) -> Result<String, String> {
    let pid = action.args.get("product_id").and_then(Value::as_str).ok_or("Tovar ko'rsatilmagan")?;
    let product = db.get_product_by_id(pid).map_err(|_| "Tovar topilmadi".to_string())?;
    match action.tool.as_str() {
        "set_sale_price" => {
            let price = int_arg(&action.args, "new_price_uzs").filter(|p| *p > 0).ok_or("Narx noto'g'ri")?;
            if price > product.sale_price.max(1).saturating_mul(10) || price.saturating_mul(10) < product.sale_price {
                return Err("Narx o'zgarishi juda katta, rad etildi".into());
            }
            db.upsert_product_with_actor(
                UpsertProductInput {
                    id: Some(product.id.clone()),
                    name: product.name.clone(),
                    barcode: product.barcode.clone(),
                    pack_barcode: product.pack_barcode.clone(),
                    category: product.category.clone(),
                    pack_qty: product.pack_qty,
                    stock_qty: product.stock_qty,
                    min_stock_qty: product.min_stock_qty,
                    cost_price: product.cost_price,
                    sale_price: price,
                    pack_sale_price: product.pack_sale_price,
                    is_marked: product.is_marked,
                },
                Default::default(),
                actor,
            )
            .map_err(|e| e.to_string())?;
            Ok(format!("{}: yangi narx {} so'm", product.name, crate::db::format_uzs(price)))
        }
        "record_intake" => {
            let units = int_arg(&action.args, "units").filter(|u| *u > 0).ok_or("Soni noto'g'ri")?;
            let cost = int_arg(&action.args, "unit_cost_uzs").filter(|c| *c >= 0).ok_or("Narx noto'g'ri")?;
            let supplier = action.args.get("supplier_name").and_then(Value::as_str).unwrap_or("").trim().to_string();
            db.record_intake(crate::db::intake::IntakeInput {
                supplier_id: None,
                supplier_name: supplier,
                product_id: product.id.clone(),
                packs_qty: 0,
                units_qty: units,
                entered_as_pack_cost: false,
                entered_price: cost,
                paid_uzs: 0,
                notes: "AI yordamchi taklifi".into(),
                created_by: actor.into(),
            })
            .map_err(|e| e.to_string())?;
            Ok(format!("{}: {units} dona kirim qilindi", product.name))
        }
        "record_writeoff" => {
            let units = int_arg(&action.args, "units").filter(|u| *u > 0).ok_or("Soni noto'g'ri")?;
            let reason = action.args.get("reason").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if reason.is_empty() {
                return Err("Sabab ko'rsatilmagan".into());
            }
            db.record_writeoff(&product.id, units, &reason, actor).map_err(|e| e.to_string())?;
            Ok(format!("{}: {units} dona hisobdan chiqarildi", product.name))
        }
        _ => Err("Noma'lum amal".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_map_to_the_real_reason() {
        assert_eq!(classify_failure(402, ""), AssistantError::NoBalance);
        assert_eq!(
            classify_failure(402, r#"{"error":"subscription_required"}"#),
            AssistantError::SubscriptionRequired
        );
        assert_eq!(classify_failure(401, ""), AssistantError::BadKey);
        assert_eq!(classify_failure(403, r#"{"error":"plan_required"}"#), AssistantError::PlanRequired);
        assert_eq!(classify_failure(403, ""), AssistantError::BadKey);
        assert_eq!(classify_failure(429, r#"{"error":"assistant_daily_limit"}"#), AssistantError::DailyLimit);
        assert_eq!(classify_failure(429, ""), AssistantError::RateLimited);
        assert_eq!(classify_failure(503, r#"{"error":"assistant_disabled"}"#), AssistantError::Disabled);
        assert_eq!(classify_failure(503, r#"{"error":"ai_busy"}"#), AssistantError::Busy);
        assert_eq!(classify_failure(504, ""), AssistantError::Timeout);
        assert_eq!(classify_failure(502, "Insufficient Balance"), AssistantError::NoBalance);
        assert_eq!(classify_failure(502, r#"{"error":"ai_provider_failed"}"#), AssistantError::Server(502));
        assert!(AssistantError::NoBalance.user_message().contains("mablag' qolmagan"));
        assert!(AssistantError::BadKey.user_message().contains("kaliti noto'g'ri"));
        assert!(AssistantError::Offline.user_message().contains("Internet yo'q"));
    }

    #[test]
    fn server_error_codes_map_to_short_uzbek_messages() {
        let c = |status: u16, code: &str| classify_failure(status, &format!(r#"{{"error":"{code}"}}"#));
        assert_eq!(c(402, "ai_balance_empty"), AssistantError::NoBalance);
        assert_eq!(c(502, "ai_key_invalid"), AssistantError::BadKey);
        assert_eq!(c(429, "ai_rate_limited"), AssistantError::RateLimited);
        assert_eq!(c(504, "ai_timeout"), AssistantError::Timeout);
        assert_eq!(c(500, "ai_key_invalid"), AssistantError::BadKey);
        assert_eq!(AssistantError::NoBalance.user_message(), "AI hisobida mablag' qolmagan.");
        assert_eq!(AssistantError::BadKey.user_message(), "AI kaliti noto'g'ri, egasi yangilashi kerak.");
        assert_eq!(AssistantError::RateLimited.user_message(), "AI hozir band, birozdan so'ng urining.");
        assert_eq!(AssistantError::Timeout.user_message(), "AI javob bermadi.");
    }

    fn db_with_product(stock: i64) -> (Database, String) {
        let db = Database::open_in_memory().unwrap();
        let p = db
            .upsert_product(UpsertProductInput {
                id: None,
                name: "Coca-Cola 1.5L".into(),
                barcode: "4780000000011".into(),
                pack_barcode: None,
                category: "Ichimlik".into(),
                pack_qty: 6,
                stock_qty: stock,
                min_stock_qty: 6,
                cost_price: 9_000,
                sale_price: 12_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .unwrap();
        (db, p.id)
    }

    fn act(tool: &str, args: Value) -> Action {
        Action { id: "a".into(), tool: tool.into(), args, summary: String::new() }
    }

    #[test]
    fn confirmed_actions_change_the_shop_and_bad_ones_are_refused() {
        let (db, pid) = db_with_product(20);
        apply_action(&db, &act("set_sale_price", json!({"product_id": pid, "new_price_uzs": 13_000})), "baxrom").unwrap();
        assert_eq!(db.get_product_by_id(&pid).unwrap().sale_price, 13_000);
        assert!(apply_action(&db, &act("set_sale_price", json!({"product_id": pid, "new_price_uzs": 500_000})), "x").is_err());
        assert!(apply_action(&db, &act("set_sale_price", json!({"product_id": pid, "new_price_uzs": 0})), "x").is_err());
        apply_action(&db, &act("record_intake", json!({"product_id": pid, "units": 10, "unit_cost_uzs": 9_500})), "baxrom").unwrap();
        assert_eq!(db.get_product_by_id(&pid).unwrap().stock_qty, 30);
        apply_action(&db, &act("record_writeoff", json!({"product_id": pid, "units": 4, "reason": "Singan"})), "baxrom").unwrap();
        assert_eq!(db.get_product_by_id(&pid).unwrap().stock_qty, 26);
        assert!(apply_action(&db, &act("record_writeoff", json!({"product_id": pid, "units": 4, "reason": ""})), "x").is_err());
        assert!(apply_action(&db, &act("delete_everything", json!({"product_id": pid})), "x").is_err());
        assert!(apply_action(&db, &act("set_sale_price", json!({"product_id": "nope", "new_price_uzs": 1})), "x").is_err());
    }

    #[test]
    fn the_confirmation_card_shows_real_numbers_from_the_shop() {
        let (db, pid) = db_with_product(20);
        let p = describe_action(&db, &act("set_sale_price", json!({"product_id": pid, "new_price_uzs": 14_000})));
        assert!(p.title.contains("Coca-Cola 1.5L"));
        assert_eq!(p.lines[0].1, "12 000 \u{2192} 14 000 so'm");
        // profit per unit: 12 000 - 9 000 = 3 000 -> 14 000 - 9 000 = 5 000
        assert_eq!(p.lines[1].1, "3 000 \u{2192} 5 000");
        assert_eq!(p.lines[1].2, 2);
        let w = describe_action(&db, &act("record_writeoff", json!({"product_id": pid, "units": 4, "reason": "Singan"})));
        assert_eq!(w.lines[2].1, "36 000 so'm");
        assert!(w.note.contains("20 \u{2192} 16"));
        // unknown product or tool: only the server's own summary is shown
        let mut unknown = act("delete_everything", json!({"product_id": pid}));
        unknown.summary = "Hammasini o'chirish".into();
        assert!(describe_action(&db, &unknown).lines.is_empty());
        assert_eq!(describe_action(&db, &unknown).title, "Hammasini o'chirish");
        assert!(describe_action(&db, &act("record_intake", json!({"product_id": "nope", "units": 1, "unit_cost_uzs": 1}))).lines.is_empty());
    }

    #[test]
    fn the_context_puts_empty_and_low_products_first_and_stays_small() {
        let (db, _pid) = db_with_product(0);
        let ctx = build_context(&db);
        let products = ctx["products"].as_array().unwrap();
        assert_eq!(products[0]["status"], "out");
        assert!(products.len() <= MAX_CONTEXT_PRODUCTS);
        assert!(ctx["today"]["sales_count"].is_number());
    }
}
