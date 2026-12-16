-- Up to v1.5.43 the Earth's orbital term of the VLSR correction compared the
-- target's J2000 ecliptic longitude with the Sun's longitude of date, an
-- angle error of ~0.38° (up to ~0.2 km/s). Recompute the stored value for
-- every galactic observation with the precessed target; see V20. OR IGNORE:
-- on a fresh database V20 has queued the same fixup and it has not run yet.
INSERT OR IGNORE INTO pending_data_fixup (name) VALUES ('recompute_vlsr_correction');
