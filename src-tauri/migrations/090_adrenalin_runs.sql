-- (16/11) Registro del arreglo de AMD Adrenalin que hace SimFleet (antes lo
-- hacía el script con su tarea programada): una fila por revisión, con si
-- cambió algo y lo que dijo cada paso.
CREATE TABLE IF NOT EXISTS adrenalin_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at TEXT NOT NULL,
    finished_at TEXT NOT NULL,
    -- 'inicio' | 'hora' | 'manual'
    trigger TEXT NOT NULL,
    -- 'sin_cambios' | 'cambios' | 'fallo' | 'pendiente'
    outcome TEXT NOT NULL,
    changed INTEGER NOT NULL DEFAULT 0,
    -- JSON: [{ "k": tipo, "key": texto, "a": [[nombre, valor]] }]
    lines TEXT NOT NULL DEFAULT '[]'
);

CREATE INDEX IF NOT EXISTS idx_adrenalin_runs_started ON adrenalin_runs(started_at);
