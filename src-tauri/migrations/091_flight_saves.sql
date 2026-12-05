-- (04/12) SimFleet's own flight autosave (#22): one row per .FLT saved
-- through SimConnect while a flight is in progress. Only the newest three of
-- each flight are kept; a flight that ended normally loses its saves.
CREATE TABLE IF NOT EXISTS flight_saves (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    flight_id INTEGER NOT NULL,
    path TEXT NOT NULL,
    created_at TEXT NOT NULL,
    -- 'auto' | 'manual'
    trigger TEXT NOT NULL,
    lat REAL,
    lon REAL,
    alt_ft INTEGER,
    agl_ft INTEGER,
    phase TEXT
);

CREATE INDEX IF NOT EXISTS idx_flight_saves_flight ON flight_saves(flight_id, created_at);
