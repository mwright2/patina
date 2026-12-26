-- One row per import that added transactions (0017).
-- AUTOINCREMENT, because these rows are deleted and a deleted import's ID
-- must never come to mean another import.
CREATE TABLE imports (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts (id) ON DELETE RESTRICT,
    -- UTC. NULL for everything imported before this table existed.
    imported_at TEXT    CHECK (imported_at IS datetime(imported_at)),
    file_name   TEXT    CHECK (file_name <> '')
) STRICT;
CREATE INDEX imports_account ON imports (account_id);

-- Which file older rows came from is unknown, so each account gets one import
-- that holds all of them.
INSERT INTO imports (account_id)
SELECT DISTINCT account_id FROM transaction_imports ORDER BY account_id;

-- SQLite can't add a NOT NULL foreign key column, so rebuild the table.
CREATE TABLE new_transaction_imports (
    account_id     INTEGER NOT NULL REFERENCES accounts (id) ON DELETE RESTRICT,
    import_key     TEXT    NOT NULL CHECK (import_key <> ''),
    import_id      INTEGER NOT NULL REFERENCES imports (id) ON DELETE RESTRICT,
    description    TEXT    NOT NULL,
    transaction_id INTEGER REFERENCES transactions (id) ON DELETE SET NULL,
    PRIMARY KEY (account_id, import_key)
) STRICT, WITHOUT ROWID;

INSERT INTO new_transaction_imports
       (account_id, import_key, import_id, description, transaction_id)
SELECT t.account_id, t.import_key, i.id, t.description, t.transaction_id
FROM transaction_imports t
JOIN imports i ON i.account_id = t.account_id;

DROP TABLE transaction_imports;
ALTER TABLE new_transaction_imports RENAME TO transaction_imports;
CREATE INDEX transaction_imports_transaction ON transaction_imports (transaction_id);
CREATE INDEX transaction_imports_import ON transaction_imports (import_id);
