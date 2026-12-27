-- Monthly budgets (0020). Months are written YYYY-MM.

-- What a category's budget is. NULL means no budget, which isn't the same as 0.
CREATE TABLE budget_amounts (
    category_id INTEGER NOT NULL REFERENCES categories (id) ON DELETE RESTRICT,
    month       TEXT    NOT NULL CHECK (month IS strftime('%Y-%m', month || '-01')),
    -- 0: from this month until the next row with 0. 1: for this month only.
    one_month   INTEGER NOT NULL CHECK (one_month IN (0, 1)),
    amount      INTEGER CHECK (amount >= 0),
    PRIMARY KEY (category_id, month, one_month)
) STRICT, WITHOUT ROWID;

-- When carrying over starts and stops.
CREATE TABLE budget_carry_overs (
    category_id     INTEGER NOT NULL REFERENCES categories (id) ON DELETE RESTRICT,
    month           TEXT    NOT NULL CHECK (month IS strftime('%Y-%m', month || '-01')),
    -- What is carried into this month. NULL means carrying over stops here.
    starting_amount INTEGER,
    PRIMARY KEY (category_id, month)
) STRICT, WITHOUT ROWID;
