-- A migration: applied once, in name order, when the server starts (db::init).
-- Add a new file (0002_….sql) for each change; never edit one already applied.
CREATE TABLE todos (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  done BOOLEAN NOT NULL DEFAULT FALSE,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
