-- Up to v1.5.46 the VLSR correction took the solar apex (R.A. 18h, Dec. +30°)
-- as J2000 coordinates, but the LSRK frame defines it for equinox B1900: an
-- error of up to ~0.3 km/s (~0.15 km/s in the galactic plane). Recompute the
-- stored value for every galactic observation; see V20. OR IGNORE: on a fresh
-- database V20 has queued the same fixup and it has not run yet.
INSERT OR IGNORE INTO pending_data_fixup (name) VALUES ('recompute_vlsr_correction');
