-- What produced each spectrum, so an archived file can say so. The processing
-- has changed between releases (RFI filter moved to full resolution, 8-bit
-- sampling, precession of J2000 targets), and the system temperature used to
-- scale frequency-switched spectra to kelvin is a configuration value that may
-- be revised. Both are recorded when the observation is saved; the version
-- running at download time, or the Tsys configured then, would be wrong for
-- older observations.
--
-- Nullable: rows saved before this migration have no record of either. tsys_k
-- is also NULL for raw-mode observations, which are not scaled by it.
ALTER TABLE observation ADD COLUMN salsa_version TEXT;
ALTER TABLE observation ADD COLUMN tsys_k REAL;
