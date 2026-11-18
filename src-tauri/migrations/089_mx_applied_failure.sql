-- (14/11) Fallos que SimFleet ha activado en el avión del simulador desde su
-- Tech Log propio (Fenix A320). Es lo único que SimFleet quita después: un
-- fallo que el piloto active a mano en el avión no está aquí y no se toca.
CREATE TABLE IF NOT EXISTS mx_applied_failure (
    target         TEXT NOT NULL,              -- fenix
    failure_id     TEXT NOT NULL,              -- ID del fallo en el avión
    registration   TEXT NOT NULL,              -- avión del Tech Log que lo pide
    component_key  TEXT NOT NULL,
    position       TEXT NOT NULL DEFAULT '',
    level          TEXT NOT NULL,              -- Failed | Degraded
    title          TEXT,                       -- nombre del fallo en el avión
    applied_at     TEXT NOT NULL,
    PRIMARY KEY (target, failure_id)
);
