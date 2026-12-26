//! Fiscalization (tax-authority receipts + QR). Provider-based so every shop can use a different
//! integration; only `off` and `mock` exist until the real tax API contract is confirmed.
mod queue;
mod providers;

pub use providers::is_known_provider;
pub use queue::{register_sale, retry_pending};

#[derive(Debug, Clone, PartialEq)]
pub struct FiscalReceipt {
    pub sale_id: String,
    pub provider: String,
    pub fiscal_sign: String,
    pub qr_url: String,
    pub registered_at: String,
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)] // `Offline` is produced by the real network providers
pub enum FiscalError {
    /// Network/service unavailable: keep the receipt queued and retry later.
    Offline(String),
    /// The authority refused this receipt: do not retry automatically.
    Rejected(String),
}

/// One receipt line with the tax identifiers a real provider needs (empty when the product has none).
#[derive(Debug, Clone, PartialEq)]
pub struct FiscalLine {
    pub name: String,
    pub barcode: String,
    /// Base units sold: dona, or GRAMS for weighed goods (the provider contract is quantity x1000 per kg, so
    /// 1 250 g = 1 250 with unit "kg").
    pub qty: i64,
    /// Unit name sent to the provider: "dona", "kg", "litr" or "metr" (no provider-specific unit code table exists
    /// yet; measured units are quantity x1000 like kg).
    pub unit: &'static str,
    /// Price per `unit` (so'm per kg for weighed goods).
    pub unit_price: i64,
    /// Rounded line total in so'm; VAT is computed from this, never from price x qty.
    pub total: i64,
    pub mxik: String,
    pub package_code: String,
    pub vat_percent: i64,
}

impl FiscalLine {
    /// Total VAT included in the line total (prices are VAT-inclusive), rounded to the nearest so'm
    /// (halves away from zero). This is a placeholder rule: the real provider's specification decides
    /// the rounding (per line or per receipt, up/down/nearest) and must be checked when it is added.
    pub fn vat_amount(&self) -> i64 {
        let divisor = 100 + self.vat_percent;
        let gross = self.total.saturating_mul(self.vat_percent);
        gross.saturating_add(gross.signum() * (divisor / 2)) / divisor
    }
}

pub trait FiscalProvider: Send + Sync {
    fn id(&self) -> &'static str;
    /// True when the authority refuses lines without an MXIK code. Such a receipt is not submitted:
    /// it waits in the queue until the owner enters the code.
    fn requires_mxik(&self) -> bool {
        false
    }
    fn submit(
        &self,
        sale: &crate::db::sales::SaleRecord,
        lines: &[FiscalLine],
        cfg: &crate::profile::FiscalConfig,
    ) -> Result<FiscalReceipt, FiscalError>;
}
