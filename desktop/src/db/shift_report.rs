//! Read-only views of a shift for the shift screens: where the drawer cash came from (Z close board K11),
//! the timeline of a shift (Ombor board O10) and the owner's default opening cash (board K8).
use super::*;

/// How the expected drawer cash of one shift is made up. All amounts are so'm; `out`/`refund_cash` are positive
/// numbers that LEAVE the drawer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShiftBreakdown {
    pub opening: i64,
    /// Receipts paid fully in cash.
    pub cash_sales: i64,
    pub cash_sales_count: i64,
    /// Cash part of receipts that were split with card / nasiya.
    pub mixed_cash: i64,
    pub refund_cash: i64,
    pub out_total: i64,
    pub out_count: i64,
    pub in_total: i64,
    /// Whatever else moved the drawer (cash repayments of nasiya) so the lines always add up to `expected`.
    pub other: i64,
    pub expected: i64,
}

/// The ONE definition of a shift's takings, used by the X report, the Z report, the receipts and the shift lists.
/// `net_revenue` = everything sold (cash + card + nasiya) minus what was refunded in this shift; it is the same
/// meaning as the analytics revenue (the sum of receipt totals, refunds being negative receipts). Nasiya is part of
/// the value sold but is shown on its own line, because no money came in for it yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShiftTotals {
    /// Cash + card + nasiya sold, before refunds.
    pub gross_sales: i64,
    /// Refunded in this shift (a positive number).
    pub refunds: i64,
    /// `gross_sales - refunds`.
    pub net_revenue: i64,
    /// The nasiya (unpaid) part of the sales.
    pub nasiya: i64,
}

impl crate::db::sales::Shift {
    pub fn totals(&self) -> ShiftTotals {
        let gross = self
            .total_cash_sales
            .saturating_add(self.total_card_sales)
            .saturating_add(self.total_debt_sales);
        ShiftTotals {
            gross_sales: gross,
            refunds: self.total_refunds,
            net_revenue: gross.saturating_sub(self.total_refunds),
            nasiya: self.total_debt_sales,
        }
    }
}

impl ShiftBreakdown {
    /// The drawer cash rebuilt from its parts. `expected` (the running counter kept on the shift) must equal this
    /// plus `other`; `other` is only ever non-zero for money that no ledger line explains.
    pub fn parts_total(&self) -> i64 {
        self.opening
            .saturating_add(self.cash_sales)
            .saturating_add(self.mixed_cash)
            .saturating_sub(self.refund_cash)
            .saturating_sub(self.out_total)
            .saturating_add(self.in_total)
    }

    /// `true` when the running counter and the recomputed parts agree (`other == 0`).
    pub fn is_balanced(&self) -> bool {
        self.other == 0
    }
}

/// One line of a shift's history (Ombor -> Smenalar -> report).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftEvent {
    pub at: String,
    pub title: String,
    pub detail: String,
}

/// Setting key: the opening cash the owner expects in every drawer (board K8 "egasi belgilagan").
pub const SETTING_DEFAULT_OPENING_CASH: &str = "default_opening_cash";
/// Blind Z close ("Ko'r sanash"): `"false"` turns it off; anything else (also a missing row) means ON.
pub const SETTING_Z_BLIND_CLOSE: &str = "z_blind_close";

impl Database {
    pub fn shift_breakdown(&self, shift_id: &str) -> DbResult<ShiftBreakdown> {
        self.with_conn(|conn| {
            let (opening, expected): (i64, i64) = conn.query_row(
                "SELECT opening_cash, expected_cash FROM shifts WHERE id = ?1",
                params![shift_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (cash_sales, cash_sales_count): (i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(cash_uzs), 0), COUNT(*) FROM sales
                 WHERE shift_id = ?1 AND is_refund = 0 AND card_uzs = 0 AND debt_uzs = 0 AND cash_uzs > 0",
                params![shift_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mixed_cash: i64 = conn.query_row(
                "SELECT COALESCE(SUM(cash_uzs), 0) FROM sales
                 WHERE shift_id = ?1 AND is_refund = 0 AND (card_uzs > 0 OR debt_uzs > 0)",
                params![shift_id],
                |r| r.get(0),
            )?;
            let refund_cash: i64 = conn.query_row(
                "SELECT COALESCE(-SUM(cash_uzs), 0) FROM sales WHERE shift_id = ?1 AND is_refund = 1",
                params![shift_id],
                |r| r.get(0),
            )?;
            let (out_total, out_count): (i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(amount_uzs), 0), COUNT(*) FROM cash_ops
                 WHERE shift_id = ?1 AND kind IN ('out', 'transfer_out')",
                params![shift_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let in_total: i64 = conn.query_row(
                "SELECT COALESCE(SUM(amount_uzs), 0) FROM cash_ops
                 WHERE shift_id = ?1 AND kind IN ('in', 'transfer_in')",
                params![shift_id],
                |r| r.get(0),
            )?;
            let mut b = ShiftBreakdown {
                opening,
                cash_sales,
                cash_sales_count,
                mixed_cash,
                refund_cash,
                out_total,
                out_count,
                in_total,
                other: 0,
                expected,
            };
            // Whatever the ledger cannot explain stays visible here instead of being hidden in a line.
            b.other = expected.saturating_sub(b.parts_total());
            Ok(b)
        })
    }

    /// Opening, cash operations, cash refunds and closing of a shift in time order.
    pub fn shift_timeline(&self, shift_id: &str) -> DbResult<Vec<ShiftEvent>> {
        let shift = self.get_shift_by_id(shift_id)?.ok_or_else(|| DbError::NotFound("Smena topilmadi".into()))?;
        let money = |v: i64| format_uzs(v.abs());
        let (opening_expected, open_note): (Option<i64>, String) = self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT opening_expected, open_note FROM shifts WHERE id = ?1",
                params![shift_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })?;
        let opening_detail = match opening_expected {
            None => format!("Boshlang'ich pul {}", money(shift.opening_cash)),
            Some(e) if e == shift.opening_cash => format!("Boshlang'ich pul {} (mos)", money(shift.opening_cash)),
            Some(e) => {
                let d = shift.opening_cash - e;
                let sign = if d < 0 { "−" } else { "+" };
                let why = if open_note.is_empty() { String::new() } else { format!(": {open_note}") };
                format!(
                    "Boshlang'ich pul {} (kutilgan {}, farq {sign} {}{why})",
                    money(shift.opening_cash),
                    money(e),
                    money(d)
                )
            }
        };
        let mut events = vec![ShiftEvent { at: shift.opened_at.clone(), title: "Smena ochildi".into(), detail: opening_detail }];
        for op in self.list_cash_ops(shift_id)? {
            let (title, sign) = match op.kind.as_str() {
                "out" => ("Kassadan chiqarish", "−"),
                "in" => ("Kassaga qo'yish", "+"),
                "transfer_out" => ("Pul uzatildi", "−"),
                _ => ("Pul qabul qilindi", "+"),
            };
            let why = if op.kind.starts_with("transfer") { "kassirlar o'rtasida".to_string() } else { op.reason.clone() };
            events.push(ShiftEvent {
                at: op.created_at.clone(),
                title: title.into(),
                detail: format!("{sign} {} · {why}", money(op.amount_uzs)),
            });
        }
        let refunds: Vec<(String, i64, i64, i64)> = self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT created_at, receipt_number, cash_uzs, total_uzs FROM sales
                 WHERE shift_id = ?1 AND is_refund = 1 ORDER BY created_at",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let kassa = self.kassa_no();
        for (at, number, cash, total) in refunds {
            let how = if cash != 0 { format!("{} naqd", money(cash)) } else { format!("{}", money(total)) };
            events.push(ShiftEvent {
                at,
                title: "Vozvrat".into(),
                detail: format!("Chek {} · − {how}", crate::db::remote::format_receipt_no(kassa, number)),
            });
        }
        if let Some(closed) = &shift.closed_at {
            let detail = if !shift.counted {
                "Tortmadagi pul sanalmagan".to_string()
            } else {
                let diff = shift.cash_diff.unwrap_or(0);
                let diff_text = match diff {
                    0 => "farq 0".to_string(),
                    d if d < 0 => format!("farq − {}", money(d)),
                    d => format!("farq + {}", money(d)),
                };
                format!("Sanalgan {} · {diff_text}", money(shift.actual_cash.unwrap_or(0)))
            };
            events.push(ShiftEvent { at: closed.clone(), title: "Smena yopildi".into(), detail });
        }
        events.sort_by(|a, b| a.at.cmp(&b.at));
        Ok(events)
    }

    /// The opening cash the owner wants in every drawer (None when it was never set).
    pub fn default_opening_cash(&self) -> Option<i64> {
        self.get_setting(SETTING_DEFAULT_OPENING_CASH)
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|v| *v > 0)
    }

    pub fn set_default_opening_cash(&self, amount: i64) -> DbResult<()> {
        if amount < 0 {
            return Err(DbError::Validation("Boshlang'ich pul manfiy bo'lishi mumkin emas".into()));
        }
        self.set_setting(SETTING_DEFAULT_OPENING_CASH, &amount.to_string())
    }

    /// True when a cashier must count the drawer before the expected cash is shown (default ON).
    pub fn z_blind_close_enabled(&self) -> bool {
        !matches!(self.get_setting(SETTING_Z_BLIND_CLOSE), Ok(Some(v)) if v.trim() == "false")
    }

    pub fn set_z_blind_close(&self, on: bool) -> DbResult<()> {
        self.set_setting(SETTING_Z_BLIND_CLOSE, if on { "true" } else { "false" })
    }

    /// Almashtirishlar of a shift: `(count, returned money, new sales money)`. Both halves are already counted in
    /// the refund / sales totals; this only shows how much of them were exchanges.
    pub fn shift_exchanges(&self, shift_id: &str) -> DbResult<ShiftExchanges> {
        self.with_conn(|conn| {
            let row = conn.query_row(
                "SELECT COUNT(DISTINCT exchange_id),
                        COALESCE(-SUM(CASE WHEN is_refund = 1 THEN total_uzs ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN is_refund = 0 THEN total_uzs ELSE 0 END), 0)
                 FROM sales WHERE shift_id = ?1 AND exchange_id <> ''",
                params![shift_id],
                |r| Ok(ShiftExchanges { count: r.get(0)?, returned: r.get(1)?, new_sales: r.get(2)? }),
            )?;
            Ok(row)
        })
    }

    /// `(label, value, highlight)` rows of the X / Z screens (empty without exchanges).
    pub fn shift_exchange_rows(&self, shift_id: &str) -> Vec<(String, String, bool)> {
        self.shift_exchanges(shift_id).map(|x| x.rows()).unwrap_or_default()
    }

    /// `(label, value)` lines of the printed X / Z report (empty without exchanges).
    pub fn shift_exchange_print_lines(&self, shift_id: &str) -> Vec<(String, String)> {
        let x = self.shift_exchanges(shift_id).unwrap_or_default();
        if x.count == 0 {
            return Vec::new();
        }
        vec![
            ("ALMASHTIRISH".to_string(), String::new()),
            ("Soni:".to_string(), format!("{} ta", x.count)),
            ("Qaytarilgan:".to_string(), format!("{} so'm", format_uzs(x.returned))),
            ("Yangi tovar:".to_string(), format!("{} so'm", format_uzs(x.new_sales))),
            ("Farq:".to_string(), format!("{} so'm", format_uzs(x.new_sales - x.returned))),
        ]
    }
}

/// Exchanges of one shift (see [`Database::shift_exchanges`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShiftExchanges {
    pub count: i64,
    pub returned: i64,
    pub new_sales: i64,
}

impl ShiftExchanges {
    pub fn rows(&self) -> Vec<(String, String, bool)> {
        if self.count == 0 {
            return Vec::new();
        }
        vec![
            (format!("Almashtirish ({} ta): qaytarilgan", self.count), format!("− {}", format_uzs(self.returned)), false),
            ("Almashtirish: yangi tovar".to_string(), format!("+ {}", format_uzs(self.new_sales)), false),
        ]
    }
}
