-- What an account held at some moment, from a bank file or typed (0022).
-- AUTOINCREMENT, because these rows are deleted and their ID is in an address
-- (0017).
CREATE TABLE account_balances (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE RESTRICT,
    -- Local time, as the bank writes it.
    as_of      TEXT    NOT NULL CHECK (as_of IS datetime(as_of)),
    amount     INTEGER NOT NULL,
    -- The total of the transactions of that day that Patina had at the time.
    day_total  INTEGER NOT NULL,
    -- The import it came from. NULL if it was typed.
    import_id  INTEGER REFERENCES imports (id) ON DELETE RESTRICT
) STRICT;
CREATE UNIQUE INDEX account_balances_account_as_of ON account_balances (account_id, as_of);
CREATE INDEX account_balances_import ON account_balances (import_id);
