-- What people chose to send, a row each. Only the day it came, so rows can't
-- be matched to anything by their time.
CREATE TABLE IF NOT EXISTS reports (
  id INTEGER PRIMARY KEY,
  day TEXT NOT NULL,
  report TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS reports_day ON reports (day);

-- How many came today, from each address (`who`, scrambled: see service.js) and
-- from everyone ('*'). Earlier days' rows are deleted.
CREATE TABLE IF NOT EXISTS counts (
  day TEXT NOT NULL,
  who TEXT NOT NULL,
  n INTEGER NOT NULL,
  PRIMARY KEY (day, who)
) WITHOUT ROWID;

-- What today's addresses are scrambled with. Deleted with them.
CREATE TABLE IF NOT EXISTS salts (
  day TEXT PRIMARY KEY,
  salt TEXT NOT NULL
) WITHOUT ROWID;
