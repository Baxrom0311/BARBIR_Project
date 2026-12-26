-- Full-Text Search (FTS5) for instant product lookup by name, barcode, or category
CREATE VIRTUAL TABLE IF NOT EXISTS products_fts USING fts5(
    name,
    sku,
    barcode,
    pack_barcode,
    category,
    content='products',
    content_rowid='rowid'
);

CREATE TRIGGER IF NOT EXISTS products_ai AFTER INSERT ON products BEGIN
    INSERT INTO products_fts(rowid, name, sku, barcode, pack_barcode, category)
    VALUES (new.rowid, new.name, new.sku, new.barcode, COALESCE(new.pack_barcode, ''), new.category);
END;

CREATE TRIGGER IF NOT EXISTS products_ad AFTER DELETE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, name, sku, barcode, pack_barcode, category)
    VALUES ('delete', old.rowid, old.name, old.sku, old.barcode, COALESCE(old.pack_barcode, ''), old.category);
END;

CREATE TRIGGER IF NOT EXISTS products_au AFTER UPDATE ON products BEGIN
    INSERT INTO products_fts(products_fts, rowid, name, sku, barcode, pack_barcode, category)
    VALUES ('delete', old.rowid, old.name, old.sku, old.barcode, COALESCE(old.pack_barcode, ''), old.category);
    INSERT INTO products_fts(rowid, name, sku, barcode, pack_barcode, category)
    VALUES (new.rowid, new.name, new.sku, new.barcode, COALESCE(new.pack_barcode, ''), new.category);
END;

