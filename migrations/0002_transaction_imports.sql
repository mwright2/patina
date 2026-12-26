-- What has been imported, for de-duplication (0012).
-- transaction_id is NULL once the transaction has been deleted.
CREATE TABLE transaction_imports (
    account_id     INTEGER NOT NULL REFERENCES accounts (id) ON DELETE RESTRICT,
    import_key     TEXT    NOT NULL CHECK (import_key <> ''),
    description    TEXT    NOT NULL,
    transaction_id INTEGER REFERENCES transactions (id) ON DELETE SET NULL,
    PRIMARY KEY (account_id, import_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX transaction_imports_transaction ON transaction_imports (transaction_id);
