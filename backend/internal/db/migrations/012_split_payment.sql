-- Split payment: a receipt can settle in cash + card + nasiya. The three amounts add up to total_uzs
-- (negative on refunds). payment_method stays as the dominant method (or whatever an old kassa sent).
-- Runs on every start: the backfill happens only the first time (when the columns are created).
DO $$
BEGIN
	IF NOT EXISTS (
		SELECT 1 FROM information_schema.columns
		WHERE table_schema = current_schema() AND table_name = 'sales' AND column_name = 'cash_uzs'
	) THEN
		ALTER TABLE sales ADD COLUMN cash_uzs BIGINT NOT NULL DEFAULT 0;
		ALTER TABLE sales ADD COLUMN card_uzs BIGINT NOT NULL DEFAULT 0;
		ALTER TABLE sales ADD COLUMN debt_uzs BIGINT NOT NULL DEFAULT 0;
		UPDATE sales SET cash_uzs = total_uzs WHERE payment_method = 'cash';
		UPDATE sales SET card_uzs = total_uzs WHERE payment_method = 'card';
		UPDATE sales SET debt_uzs = total_uzs WHERE payment_method = 'debt';
	END IF;
END $$;
