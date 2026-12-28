use crate::db::{enqueue_outbox, new_id, now_iso, tashkent_day_utc_bounds, Database, DbError, DbResult};
use crate::validation::{validate_entity_name, validate_uz_phone};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Customer {
    pub id: String,
    pub full_name: String,
    pub phone: String,
    pub debt_uzs: i64,
    pub notes: String,
    #[serde(default)]
    pub last_tx_date: Option<String>,
    #[serde(default)]
    pub last_tx_type: Option<String>,
    #[serde(default)]
    pub last_tx_amount: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDebtTx {
    pub id: String,
    pub customer_id: String,
    pub customer_name: String,
    pub sale_id: Option<String>,
    pub receipt_number: Option<i64>,
    /// `'debt'` | `'payment'`
    pub tx_type: String,
    /// `'cash'` | `'card'` | `'debt'`
    pub payment_method: String,
    pub amount_uzs: i64,
    pub balance_after_uzs: i64,
    pub note: String,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct CustomerDebtSummary {
    pub total_debt_uzs: i64,
    pub active_debtors_count: i64,
    pub repaid_today_uzs: i64,
}

/// Queues a customer ledger line for the other kassas (same transaction as the local change). The payload keeps
/// the serialized [`CustomerDebtTx`] fields (tx `id` is the idempotency key, identical to the local row) and adds
/// the customer's phone plus this kassa's number. Only this event changes remote balances, never a `sale`.
pub(crate) fn enqueue_customer_debt_tx(tx: &rusqlite::Transaction<'_>, rec: &CustomerDebtTx) -> DbResult<()> {
    let phone: String = tx
        .query_row("SELECT phone FROM customers WHERE id = ?1", params![rec.customer_id], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let mut payload = serde_json::to_value(rec)?;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("customer_phone".into(), serde_json::Value::from(phone));
        obj.insert("kassa_no".into(), serde_json::Value::from(crate::db::remote::kassa_no_conn(tx)));
    }
    enqueue_outbox(tx, "customer_debt_tx", &rec.id, &payload)
}

impl Database {
    /// Creates a new Nasiya customer (or returns existing match by phone/name).
    pub fn create_customer(
        &self,
        full_name: &str,
        phone: &str,
        initial_debt_uzs: i64,
        notes: &str,
        created_by: &str,
    ) -> DbResult<Customer> {
        let trimmed_name = validate_entity_name(full_name, "Mijoz F.I.Sh.", 2, 80)?;
        let trimmed_phone = validate_uz_phone(phone, false)?;
        if initial_debt_uzs < 0 {
            return Err(DbError::Validation(
                "Boshlang'ich qarz manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        let initial_debt = initial_debt_uzs;
        let id = new_id();
        let now = now_iso();

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let dup_exists: Option<String> = if !trimmed_phone.is_empty() {
                tx.query_row(
                    "SELECT full_name FROM customers
                     WHERE phone = ?1 OR lower(full_name) = lower(?2)
                     LIMIT 1",
                    params![trimmed_phone, trimmed_name],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                tx.query_row(
                    "SELECT full_name FROM customers WHERE lower(full_name) = lower(?1) LIMIT 1",
                    params![trimmed_name],
                    |r| r.get(0),
                )
                .optional()?
            };
            if let Some(existing_name) = dup_exists {
                return Err(DbError::Validation(format!(
                    "Bu mijoz ro'yxatda allaqachon mavjud: {existing_name}"
                )));
            }
            tx.execute(
                "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![id, trimmed_name, trimmed_phone, initial_debt, notes.trim(), now],
            )?;
            // The profile reaches the cloud and the other kassas even without a ledger line.
            crate::db::profile_sync::enqueue_party_upsert(
                &tx,
                crate::db::profile_sync::Party::Customer,
                &id,
                crate::db::profile_sync::PARTY_ALL,
                true,
            )?;

            let mut last_date = None;
            let mut last_type = None;
            let mut last_amount = None;
            if initial_debt > 0 {
                let tx_id = new_id();
                tx.execute(
                    "INSERT INTO customer_debt_txs (
                        id, customer_id, sale_id, receipt_number, tx_type, payment_method,
                        amount_uzs, balance_after_uzs, note, created_by, created_at
                     ) VALUES (?1, ?2, NULL, NULL, 'debt', 'debt', ?3, ?4, ?5, ?6, ?7)",
                    params![
                        tx_id,
                        id,
                        initial_debt,
                        initial_debt,
                        "Boshlang'ich nasiya qarzi",
                        created_by,
                        now,
                    ],
                )?;
                enqueue_customer_debt_tx(
                    &tx,
                    &CustomerDebtTx {
                        id: tx_id.clone(),
                        customer_id: id.clone(),
                        customer_name: trimmed_name.to_string(),
                        sale_id: None,
                        receipt_number: None,
                        tx_type: "debt".to_string(),
                        payment_method: "debt".to_string(),
                        amount_uzs: initial_debt,
                        balance_after_uzs: initial_debt,
                        note: "Boshlang'ich nasiya qarzi".to_string(),
                        created_by: created_by.to_string(),
                        created_at: now.clone(),
                    },
                )?;
                last_date = Some(now.clone());
                last_type = Some("debt".to_string());
                last_amount = Some(initial_debt);
            }

            tx.commit()?;
            Ok(Customer {
                id,
                full_name: trimmed_name.to_string(),
                phone: trimmed_phone.to_string(),
                debt_uzs: initial_debt,
                notes: notes.trim().to_string(),
                last_tx_date: last_date,
                last_tx_type: last_type,
                last_tx_amount: last_amount,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    pub fn list_customers(&self, query: &str, only_debtors: bool) -> DbResult<Vec<Customer>> {
        let q = query.trim().to_lowercase();
        let like_pattern = format!("%{q}%");
        self.with_conn(|conn| {
            let sql = if only_debtors {
                "SELECT c.id, c.full_name, c.phone, c.debt_uzs, c.notes, c.created_at, c.updated_at,
                        lt.created_at, lt.tx_type, lt.amount_uzs
                 FROM customers c
                 LEFT JOIN customer_debt_txs lt ON lt.id = (
                     SELECT t.id FROM customer_debt_txs t
                     WHERE t.customer_id = c.id
                     ORDER BY t.created_at DESC, t.rowid DESC
                     LIMIT 1
                 )
                 WHERE c.debt_uzs > 0
                   AND (?1 = '' OR lower(c.full_name) LIKE ?2 OR lower(c.phone) LIKE ?2)
                 ORDER BY c.debt_uzs DESC, c.updated_at DESC, c.full_name ASC"
            } else {
                "SELECT c.id, c.full_name, c.phone, c.debt_uzs, c.notes, c.created_at, c.updated_at,
                        lt.created_at, lt.tx_type, lt.amount_uzs
                 FROM customers c
                 LEFT JOIN customer_debt_txs lt ON lt.id = (
                     SELECT t.id FROM customer_debt_txs t
                     WHERE t.customer_id = c.id
                     ORDER BY t.created_at DESC, t.rowid DESC
                     LIMIT 1
                 )
                 WHERE (?1 = '' OR lower(c.full_name) LIKE ?2 OR lower(c.phone) LIKE ?2)
                 ORDER BY CASE WHEN c.debt_uzs > 0 THEN 0 ELSE 1 END,
                          c.debt_uzs DESC, c.updated_at DESC, c.full_name ASC"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt
                .query_map(params![q, like_pattern], |r| {
                    Ok(Customer {
                        id: r.get(0)?,
                        full_name: r.get(1)?,
                        phone: r.get(2)?,
                        debt_uzs: r.get(3)?,
                        notes: r.get(4)?,
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                        last_tx_date: r.get(7)?,
                        last_tx_type: r.get(8)?,
                        last_tx_amount: r.get(9)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Customers for the nasiya picker of the sale dialog: with an empty `query` the ones with the most recent debt
    /// activity first (the usual faces), otherwise the best matches of name / phone. Debtors and clean customers alike.
    pub fn list_sale_customers(&self, query: &str, limit: i64) -> DbResult<Vec<Customer>> {
        let q = query.trim().to_lowercase();
        let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let like_pattern = format!("%{escaped}%");
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.full_name, c.phone, c.debt_uzs, c.notes, c.created_at, c.updated_at
                 FROM customers c
                 WHERE (?1 = '' OR lower(c.full_name) LIKE ?2 ESCAPE '\\' OR lower(c.phone) LIKE ?2 ESCAPE '\\')
                 ORDER BY COALESCE((SELECT MAX(t.created_at) FROM customer_debt_txs t WHERE t.customer_id = c.id), c.updated_at) DESC,
                          c.rowid DESC
                 LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![q, like_pattern, limit.max(1)], |r| {
                    Ok(Customer {
                        id: r.get(0)?,
                        full_name: r.get(1)?,
                        phone: r.get(2)?,
                        debt_uzs: r.get(3)?,
                        notes: r.get(4)?,
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                        last_tx_date: None,
                        last_tx_type: None,
                        last_tx_amount: None,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn customer_debt_summary(&self) -> DbResult<CustomerDebtSummary> {
        let (today_start, today_end, _) = tashkent_day_utc_bounds(0);
        self.with_conn(|conn| {
            let (total_debt_uzs, active_debtors_count): (i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN debt_uzs ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN 1 ELSE 0 END), 0)
                 FROM customers",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let repaid_today_uzs: i64 = conn.query_row(
                "SELECT COALESCE(SUM(amount_uzs), 0)
                 FROM customer_debt_txs
                 WHERE tx_type = 'payment' AND created_at >= ?1 AND created_at < ?2",
                params![today_start, today_end],
                |r| r.get(0),
            )?;
            Ok(CustomerDebtSummary {
                total_debt_uzs,
                active_debtors_count,
                repaid_today_uzs,
            })
        })
    }

    pub fn list_customer_txs(
        &self,
        customer_id: Option<&str>,
        limit: i64,
    ) -> DbResult<Vec<CustomerDebtTx>> {
        self.with_conn(|conn| {
            let out = if let Some(cid) = customer_id.filter(|s| !s.trim().is_empty()) {
                let mut stmt = conn.prepare(
                    "SELECT t.id, t.customer_id, c.full_name, t.sale_id, t.receipt_number,
                            t.tx_type, t.payment_method, t.amount_uzs, t.balance_after_uzs,
                            t.note, t.created_by, t.created_at
                     FROM customer_debt_txs t
                     JOIN customers c ON c.id = t.customer_id
                     WHERE t.customer_id = ?1
                     ORDER BY t.created_at DESC, t.rowid DESC
                     LIMIT ?2",
                )?;
                let rows = stmt
                    .query_map(params![cid, limit.max(1)], |r| {
                        Ok(CustomerDebtTx {
                            id: r.get(0)?,
                            customer_id: r.get(1)?,
                            customer_name: r.get(2)?,
                            sale_id: r.get(3)?,
                            receipt_number: r.get(4)?,
                            tx_type: r.get(5)?,
                            payment_method: r.get(6)?,
                            amount_uzs: r.get(7)?,
                            balance_after_uzs: r.get(8)?,
                            note: r.get(9)?,
                            created_by: r.get(10)?,
                            created_at: r.get(11)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            } else {
                let mut stmt = conn.prepare(
                    "SELECT t.id, t.customer_id, c.full_name, t.sale_id, t.receipt_number,
                            t.tx_type, t.payment_method, t.amount_uzs, t.balance_after_uzs,
                            t.note, t.created_by, t.created_at
                     FROM customer_debt_txs t
                     JOIN customers c ON c.id = t.customer_id
                     ORDER BY t.created_at DESC, t.rowid DESC
                     LIMIT ?1",
                )?;
                let rows = stmt
                    .query_map(params![limit.max(1)], |r| {
                        Ok(CustomerDebtTx {
                            id: r.get(0)?,
                            customer_id: r.get(1)?,
                            customer_name: r.get(2)?,
                            sale_id: r.get(3)?,
                            receipt_number: r.get(4)?,
                            tx_type: r.get(5)?,
                            payment_method: r.get(6)?,
                            amount_uzs: r.get(7)?,
                            balance_after_uzs: r.get(8)?,
                            note: r.get(9)?,
                            created_by: r.get(10)?,
                            created_at: r.get(11)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            Ok(out)
        })
    }

    /// Records a customer debt repayment (or additional manual debt), updates `customers.debt_uzs`,
    /// updates the currently open shift's cash drawer (`expected_cash`) when repaid in Cash,
    /// and writes to `sync_outbox` atomically.
    pub fn record_customer_debt_tx(
        &self,
        customer_id: &str,
        tx_type: &str,
        amount_uzs: i64,
        payment_method: &str,
        note: &str,
        created_by: &str,
    ) -> DbResult<CustomerDebtTx> {
        self.record_customer_debt_tx_in_shift(customer_id, tx_type, amount_uzs, payment_method, note, created_by, None)
    }

    /// Same as [`record_customer_debt_tx`]; cash repaid goes into the given OPEN shift (the cashier who took it).
    /// `None` keeps the old behaviour (the most recently opened shift).
    #[allow(clippy::too_many_arguments)]
    pub fn record_customer_debt_tx_in_shift(
        &self,
        customer_id: &str,
        tx_type: &str,
        amount_uzs: i64,
        payment_method: &str,
        note: &str,
        created_by: &str,
        shift_id: Option<&str>,
    ) -> DbResult<CustomerDebtTx> {
        self.record_customer_debt_tx_inner(
            customer_id, tx_type, amount_uzs, payment_method, note, created_by, shift_id, true,
        )
    }

    /// A repayment taken by someone WITHOUT an open shift (the owner, a clerk): the ledger and the customer's debt
    /// change, but the cash is not added to any cashier's drawer (it would show up as a false surplus at their Z).
    pub fn record_customer_debt_tx_no_drawer(
        &self,
        customer_id: &str,
        tx_type: &str,
        amount_uzs: i64,
        payment_method: &str,
        note: &str,
        created_by: &str,
    ) -> DbResult<CustomerDebtTx> {
        self.record_customer_debt_tx_inner(customer_id, tx_type, amount_uzs, payment_method, note, created_by, None, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn record_customer_debt_tx_inner(
        &self,
        customer_id: &str,
        tx_type: &str,
        amount_uzs: i64,
        payment_method: &str,
        note: &str,
        created_by: &str,
        shift_id: Option<&str>,
        credit_drawer: bool,
    ) -> DbResult<CustomerDebtTx> {
        if amount_uzs <= 0 {
            return Err(DbError::Validation("Summa 0 dan katta bo'lishi kerak".into()));
        }
        let kind = match tx_type {
            "payment" | "debt" => tx_type,
            _ => return Err(DbError::Validation("Noto'g'ri operatsiya turi".into())),
        };
        let pm = match payment_method {
            "card" => "card",
            "debt" => "debt",
            _ => "cash",
        };
        let tx_id = new_id();
        let now = now_iso();

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let (full_name, old_debt): (String, i64) = tx
                .query_row(
                    "SELECT full_name, debt_uzs FROM customers WHERE id = ?1",
                    params![customer_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound("Mijoz topilmadi".into()))?;

            let effective_amount = if kind == "payment" {
                if old_debt <= 0 {
                    return Err(DbError::Validation("Bu mijozning qarzi qolmagan".into()));
                }
                if amount_uzs > old_debt {
                    return Err(DbError::Validation(format!(
                        "To'lov summasi mijoz qarzidan ({} so'm) katta bo'lishi mumkin emas!",
                        crate::db::format_uzs(old_debt)
                    )));
                }
                amount_uzs
            } else {
                amount_uzs
            };

            let new_debt = if kind == "payment" {
                (old_debt - effective_amount).max(0)
            } else {
                old_debt.saturating_add(effective_amount)
            };

            tx.execute(
                "UPDATE customers SET debt_uzs = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_debt, now, customer_id],
            )?;

            // When a customer repays Nasiya in Cash, add that cash to the open shift's expected drawer!
            if kind == "payment" && pm == "cash" && credit_drawer {
                let open_shift_id: Option<String> = tx
                    .query_row(
                        "SELECT id FROM shifts WHERE status = 'open' AND (?1 IS NULL OR id = ?1)
                         ORDER BY opened_at DESC LIMIT 1",
                        params![shift_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(sid) = open_shift_id {
                    tx.execute(
                        "UPDATE shifts SET expected_cash = expected_cash + ?1 WHERE id = ?2",
                        params![effective_amount, sid],
                    )?;
                }
            }

            let clean_note = if note.trim().is_empty() {
                if kind == "payment" {
                    if pm == "card" {
                        "Nasiya to'lovi (Karta)".to_string()
                    } else {
                        "Nasiya to'lovi (Naqd)".to_string()
                    }
                } else {
                    "Qo'shimcha nasiya".to_string()
                }
            } else {
                note.trim().to_string()
            };

            tx.execute(
                "INSERT INTO customer_debt_txs (
                    id, customer_id, sale_id, receipt_number, tx_type, payment_method,
                    amount_uzs, balance_after_uzs, note, created_by, created_at
                 ) VALUES (?1, ?2, NULL, NULL, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    tx_id,
                    customer_id,
                    kind,
                    pm,
                    effective_amount,
                    new_debt,
                    clean_note,
                    created_by,
                    now,
                ],
            )?;

            let rec = CustomerDebtTx {
                id: tx_id.clone(),
                customer_id: customer_id.to_string(),
                customer_name: full_name,
                sale_id: None,
                receipt_number: None,
                tx_type: kind.to_string(),
                payment_method: pm.to_string(),
                amount_uzs: effective_amount,
                balance_after_uzs: new_debt,
                note: clean_note,
                created_by: created_by.to_string(),
                created_at: now,
            };

            enqueue_customer_debt_tx(&tx, &rec)?;
            tx.commit()?;
            Ok(rec)
        })
    }
}
