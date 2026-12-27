-- Rules that categorize transactions by payee (0019).
-- AUTOINCREMENT, because rules are deleted and a page left open on a deleted
-- one must never change another (0017).
CREATE TABLE category_rules (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    pattern     TEXT    NOT NULL COLLATE NOCASE CHECK (pattern <> ''),
    category_id INTEGER NOT NULL REFERENCES categories (id) ON DELETE RESTRICT
) STRICT;
CREATE UNIQUE INDEX category_rules_pattern ON category_rules (pattern);
CREATE INDEX category_rules_category ON category_rules (category_id);
