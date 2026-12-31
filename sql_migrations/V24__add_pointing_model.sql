-- Pointing models, one row per model. Rows are only ever added: the newest
-- row of a telescope is the one in use, and together with an observation's
-- telescope and start time the table tells which model it was made with.
-- No row means that no model was applied.
CREATE TABLE pointing_model (
    id INTEGER PRIMARY KEY,
    telescope_id TEXT NOT NULL,
    valid_from INTEGER NOT NULL, -- unix time, set by the server
    az_offset_deg REAL NOT NULL,
    el_offset_deg REAL NOT NULL,
    tilt_north_deg REAL NOT NULL,
    tilt_east_deg REAL NOT NULL,
    accuracy_deg REAL, -- typical remaining error, if measured
    note TEXT NOT NULL DEFAULT '',
    -- 1 after the controller's own position was rewritten: the offsets then
    -- have to be measured again.
    needs_check INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX pointing_model_telescope ON pointing_model (telescope_id, valid_from);
