use super::{FiscalError, FiscalLine, FiscalProvider, FiscalReceipt};
use crate::db::sales::SaleRecord;
use crate::profile::FiscalConfig;

pub fn is_known_provider(id: &str) -> bool {
    matches!(id, "off" | "mock")
}

/// Returns the provider for an id; `off` (or unknown) means no fiscalization.
pub fn provider_for(id: &str) -> Option<Box<dyn FiscalProvider>> {
    match id {
        "mock" => Some(Box::new(MockProvider)),
        #[cfg(test)]
        "test-mxik" => Some(Box::new(MxikRequiredProvider)),
        _ => None,
    }
}

/// Deterministic fake provider for development and tests; never talks to the network.
pub struct MockProvider;

impl FiscalProvider for MockProvider {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn submit(&self, sale: &SaleRecord, _lines: &[FiscalLine], cfg: &FiscalConfig) -> Result<FiscalReceipt, FiscalError> {
        if sale.total_uzs < 0 {
            return Err(FiscalError::Rejected("Manfiy summa".into()));
        }
        let sign: String = sale.id.chars().filter(|c| c.is_ascii_alphanumeric()).rev().take(12).collect();
        Ok(FiscalReceipt {
            sale_id: sale.id.clone(),
            provider: self.id().into(),
            fiscal_sign: sign.to_uppercase(),
            qr_url: format!("https://mock.fiscal.invalid/check?t={}&s={}&n={}", cfg.tin, sale.total_uzs, sale.receipt_number),
            registered_at: crate::db::now_iso(),
        })
    }
}

/// Test-only stand-in for a provider that insists on MXIK codes (the mock behaviour otherwise).
#[cfg(test)]
struct MxikRequiredProvider;

#[cfg(test)]
impl FiscalProvider for MxikRequiredProvider {
    fn id(&self) -> &'static str {
        "test-mxik"
    }

    fn requires_mxik(&self) -> bool {
        true
    }

    fn submit(&self, sale: &SaleRecord, lines: &[FiscalLine], cfg: &FiscalConfig) -> Result<FiscalReceipt, FiscalError> {
        assert!(lines.iter().all(|l| !l.mxik.is_empty()), "submitted without MXIK");
        MockProvider.submit(sale, lines, cfg)
    }
}
