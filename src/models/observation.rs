use std::sync::Arc;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::coords::{ONSALA_LOCATION, horizontal_from_equatorial, horizontal_from_galactic};
use crate::error::InternalError;
use crate::fits::Keyword;
use crate::models::telescope_types::{ObservationMode, ReceiverConfiguration};
use crate::models::user::User;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Observation {
    pub id: i64,
    pub user_id: i64,
    pub telescope_id: String,
    pub start_time: DateTime<Utc>,
    pub coordinate_system: String,
    pub target_x: f64,
    pub target_y: f64,
    pub integration_time_secs: f64,
    pub frequencies_json: String,
    pub amplitudes_json: String,
    pub vlsr_correction_mps: Option<f64>,
    pub az_offset_deg: Option<f64>,
    pub el_offset_deg: Option<f64>,
    /// Receiver settings the spectrum was taken with. `None` for observations
    /// recorded before these were stored (migration V18).
    pub gain_db: Option<f64>,
    pub center_freq_hz: Option<f64>,
    pub ref_freq_hz: Option<f64>,
    pub bandwidth_hz: Option<f64>,
    pub spectral_channels: Option<i64>,
    pub observation_mode: Option<String>,
    pub rfi_filter: Option<bool>,
    /// The SALSA release that recorded the observation, and the system
    /// temperature its spectrum was scaled by (frequency-switched only).
    /// `None` for observations saved before V22.
    pub salsa_version: Option<String>,
    pub tsys_k: Option<f64>,
}

/// One recorded setting of an observation, in the form both download formats
/// need: a labelled line for the CSV header and, where FITS has a place for
/// it, a header keyword. Built in one place, [`Observation::settings`], so the
/// two formats cannot drift apart again: the CSV carried the receiver settings
/// for a month before the FITS header had any of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub label: &'static str,
    /// The value as the CSV writes it, with its unit.
    pub text: String,
    /// `None` when FITS already says it another way (the channel count is
    /// `NAXIS1`).
    pub fits: Option<Keyword>,
}

/// The metadata the archive list page renders, without the spectrum blobs.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ObservationSummary {
    pub id: i64,
    pub user_id: i64,
    pub telescope_id: String,
    pub start_time: DateTime<Utc>,
    pub coordinate_system: String,
    pub target_x: f64,
    pub target_y: f64,
    pub integration_time_secs: f64,
}

/// Satellite observations store `gnss:<satellite name>` as their coordinate
/// system. The archive filter offers them all as this one choice, since a
/// choice per satellite would bury the others.
pub const GNSS: &str = "gnss";

/// Narrows the archive list. Every field is optional; `None` matches all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObservationFilter {
    /// Inclusive lower bound on `start_time`, unix seconds.
    pub start_after: Option<i64>,
    /// Exclusive upper bound on `start_time`, unix seconds.
    pub start_before: Option<i64>,
    pub coordinate_system: Option<String>,
    pub telescope_id: Option<String>,
}

impl ObservationFilter {
    pub fn is_active(&self) -> bool {
        *self != Self::default()
    }

    /// WHERE clause and its parameters for the list and count queries.
    /// `user_id` of `None` means every user's observations (admin view).
    ///
    /// Built from only the conditions in use, rather than static
    /// `(?n IS NULL OR ...)` terms, because SQLite plans a statement before
    /// seeing its parameters: an optional user_id term would stop the common
    /// per-user query from using idx_observation_user_start.
    fn where_clause(&self, user_id: Option<i64>) -> (String, Vec<rusqlite::types::Value>) {
        use rusqlite::types::Value;
        let mut clauses = vec![];
        let mut params = vec![];
        let mut add = |clause: &str, value: Value| {
            params.push(value);
            clauses.push(format!("{clause} (?{})", params.len()));
        };
        if let Some(id) = user_id {
            add("user_id =", Value::Integer(id));
        }
        if let Some(t) = self.start_after {
            add("start_time >=", Value::Integer(t));
        }
        if let Some(t) = self.start_before {
            add("start_time <", Value::Integer(t));
        }
        if let Some(c) = &self.coordinate_system {
            if c == GNSS {
                add(
                    "substr(coordinate_system, 1, 5) =",
                    Value::Text(format!("{GNSS}:")),
                );
            } else {
                add("coordinate_system =", Value::Text(c.clone()));
            }
        }
        if let Some(t) = &self.telescope_id {
            add("telescope_id =", Value::Text(t.clone()));
        }
        if clauses.is_empty() {
            clauses.push("1".to_string());
        }
        (clauses.join(" AND "), params)
    }
}

/// The distinct values of `column` for the archive filter. Two query shapes
/// rather than one `?1 IS NULL OR user_id = ?1`: SQLite cannot use an index
/// for that OR, so every user's archive page would read the whole observation
/// table. With a plain `user_id = ?1` it reads only that user's rows via
/// idx_observation_user_start.
fn filter_options_sql(column: &str, per_user: bool) -> String {
    let where_clause = if per_user { "WHERE user_id = (?1)" } else { "" };
    format!("SELECT DISTINCT {column} FROM observation {where_clause} ORDER BY {column}")
}

/// Every column of `observation`, in the order [`map_observation_row`] reads
/// them. Kept next to the mapper so the two cannot drift apart.
const OBSERVATION_COLUMNS: &str = "id, user_id, telescope_id, start_time, coordinate_system, \
     target_x, target_y, integration_time_secs, frequencies_json, amplitudes_json, \
     vlsr_correction_mps, az_offset_deg, el_offset_deg, gain_db, center_freq_hz, ref_freq_hz, \
     bandwidth_hz, spectral_channels, observation_mode, rfi_filter, salsa_version, tsys_k";

fn map_observation_row(row: &rusqlite::Row) -> rusqlite::Result<Observation> {
    Ok(Observation {
        id: row.get(0)?,
        user_id: row.get(1)?,
        telescope_id: row.get(2)?,
        start_time: DateTime::<Utc>::from_timestamp(row.get(3)?, 0).unwrap_or_default(),
        coordinate_system: row.get(4)?,
        target_x: row.get(5)?,
        target_y: row.get(6)?,
        integration_time_secs: row.get(7)?,
        frequencies_json: row.get(8)?,
        amplitudes_json: row.get(9)?,
        vlsr_correction_mps: row.get(10)?,
        az_offset_deg: row.get(11)?,
        el_offset_deg: row.get(12)?,
        gain_db: row.get(13)?,
        center_freq_hz: row.get(14)?,
        ref_freq_hz: row.get(15)?,
        bandwidth_hz: row.get(16)?,
        spectral_channels: row.get(17)?,
        observation_mode: row.get(18)?,
        rfi_filter: row.get(19)?,
        salsa_version: row.get(20)?,
        tsys_k: row.get(21)?,
    })
}

impl Observation {
    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        connection: Arc<Mutex<Connection>>,
        user: &User,
        telescope_id: &str,
        start_time: DateTime<Utc>,
        coordinate_system: &str,
        target_x: f64,
        target_y: f64,
        integration_time_secs: f64,
        frequencies_json: &str,
        amplitudes_json: &str,
        vlsr_correction_mps: Option<f64>,
        az_offset_deg: Option<f64>,
        el_offset_deg: Option<f64>,
        receiver: &ReceiverConfiguration,
        tsys_k: Option<f64>,
    ) -> Result<(), InternalError> {
        // Only frequency-switched spectra are scaled by Tsys.
        let tsys_k = tsys_k.filter(|_| receiver.mode == ObservationMode::FreqSwitched);
        let conn = connection.lock().await;
        conn.execute(
            "INSERT INTO observation (user_id, telescope_id, start_time, coordinate_system, target_x, target_y, integration_time_secs, frequencies_json, amplitudes_json, vlsr_correction_mps, az_offset_deg, el_offset_deg, gain_db, center_freq_hz, ref_freq_hz, bandwidth_hz, spectral_channels, observation_mode, rfi_filter, salsa_version, tsys_k)
                 VALUES ((?1), (?2), (?3), (?4), (?5), (?6), (?7), (?8), (?9), (?10), (?11), (?12), (?13), (?14), (?15), (?16), (?17), (?18), (?19), (?20), (?21))",
            // `params!` rather than a tuple: rusqlite only implements `Params`
            // for tuples up to 16 elements, and this is past that.
            rusqlite::params![
                &user.id,
                telescope_id,
                start_time.timestamp(),
                coordinate_system,
                target_x,
                target_y,
                integration_time_secs,
                frequencies_json,
                amplitudes_json,
                vlsr_correction_mps,
                az_offset_deg,
                el_offset_deg,
                receiver.gain_db,
                receiver.center_freq_hz,
                receiver.ref_freq_hz,
                receiver.bandwidth_hz,
                receiver.spectral_channels as i64,
                format!("{:?}", receiver.mode),
                receiver.rfi_filter,
                env!("CARGO_PKG_VERSION"),
                tsys_k,
            ],
        )
        .map_err(|err| InternalError::new(format!("Failed to insert observation in db: {err}")))?;
        Ok(())
    }

    /// One page of the archive list.
    ///
    /// Deliberately returns [`ObservationSummary`] rather than `Observation`:
    /// the list template renders metadata only, and the two spectrum columns
    /// are several tens of kilobytes of JSON per row that would be read off
    /// disk and parsed just to be dropped. The full row is only ever needed by
    /// the download endpoints, which go through [`Observation::fetch_one`].
    pub async fn fetch_summaries_page(
        connection: Arc<Mutex<Connection>>,
        user_id: Option<i64>,
        filter: &ObservationFilter,
        page_size: i64,
        offset: i64,
    ) -> Result<Vec<ObservationSummary>, InternalError> {
        let (where_clause, mut params) = filter.where_clause(user_id);
        let n = params.len();
        params.push(page_size.into());
        params.push(offset.into());
        let conn = connection.lock().await;
        let mut stmt = conn.prepare(&format!(
            "SELECT id, user_id, telescope_id, start_time, coordinate_system, target_x, target_y, integration_time_secs
             FROM observation
             WHERE {where_clause}
             ORDER BY start_time DESC
             LIMIT (?{}) OFFSET (?{})",
            n + 1,
            n + 2
        ))?;
        let summaries = stmt.query_map(rusqlite::params_from_iter(params), |row| {
            Ok(ObservationSummary {
                id: row.get(0)?,
                user_id: row.get(1)?,
                telescope_id: row.get(2)?,
                start_time: DateTime::<Utc>::from_timestamp(row.get(3)?, 0).unwrap_or_default(),
                coordinate_system: row.get(4)?,
                target_x: row.get(5)?,
                target_y: row.get(6)?,
                integration_time_secs: row.get(7)?,
            })
        })?;

        summaries
            .collect::<Result<Vec<_>, _>>()
            .map_err(InternalError::from)
    }

    /// `user_id` of `None` counts every user's observations.
    pub async fn count(
        connection: Arc<Mutex<Connection>>,
        user_id: Option<i64>,
        filter: &ObservationFilter,
    ) -> Result<i64, InternalError> {
        let (where_clause, params) = filter.where_clause(user_id);
        let conn = connection.lock().await;
        conn.query_row(
            &format!("SELECT COUNT(*) FROM observation WHERE {where_clause}"),
            rusqlite::params_from_iter(params),
            |row| row.get(0),
        )
        .map_err(|err| InternalError::new(format!("Failed to count observations: {err}")))
    }

    /// The telescopes and coordinate systems there are observations for,
    /// each sorted — the choices the archive filter offers, with every
    /// satellite folded into [`GNSS`]. `user_id` of `None` means across all
    /// users.
    pub async fn filter_options(
        connection: Arc<Mutex<Connection>>,
        user_id: Option<i64>,
    ) -> Result<(Vec<String>, Vec<String>), InternalError> {
        let conn = connection.lock().await;
        let distinct = |column: &str| -> Result<Vec<String>, InternalError> {
            let mut stmt = conn.prepare(&filter_options_sql(column, user_id.is_some()))?;
            // Binds ?1 only when there is a user: an Option iterates as 0 or 1 values.
            let values = stmt.query_map(rusqlite::params_from_iter(user_id), |row| row.get(0))?;
            values
                .collect::<Result<Vec<_>, _>>()
                .map_err(InternalError::from)
        };
        let mut coords = distinct("coordinate_system")?;
        for c in &mut coords {
            if c.starts_with(&format!("{GNSS}:")) {
                *c = GNSS.to_string();
            }
        }
        // Still sorted: "gnss:…" values all sort together.
        coords.dedup();
        Ok((distinct("telescope_id")?, coords))
    }

    pub async fn delete(
        connection: Arc<Mutex<Connection>>,
        id: i64,
        user: &User,
    ) -> Result<(), InternalError> {
        let conn = connection.lock().await;
        // Admins may delete anyone's observation; others only their own.
        conn.execute(
            "DELETE FROM observation WHERE id = (?1) AND ((?2) OR user_id = (?3))",
            rusqlite::params![id, user.is_admin, user.id],
        )
        .map_err(|err| InternalError::new(format!("Failed to delete observation: {err}")))?;
        Ok(())
    }

    pub async fn fetch_one(
        connection: Arc<Mutex<Connection>>,
        id: i64,
        user_id: Option<i64>,
    ) -> Result<Option<Observation>, InternalError> {
        let conn = connection.lock().await;
        let mut stmt = conn.prepare(&format!(
            "SELECT {OBSERVATION_COLUMNS}
                 FROM observation
                 WHERE id = (?1) AND ((?2) IS NULL OR user_id = (?2))"
        ))?;
        let mut observations =
            stmt.query_map(rusqlite::params![id, user_id], map_observation_row)?;

        match observations.next() {
            Some(Ok(obs)) => Ok(Some(obs)),
            Some(Err(err)) => Err(InternalError::new(format!("Failed to map row: {err}"))),
            None => Ok(None),
        }
    }

    /// Commanded azimuth/elevation in degrees at the start of the
    /// observation, including any pointing offsets. Horizontal-type
    /// targets (horizontal, sun, gnss) store az/el as the target
    /// coordinates; equatorial and galactic targets are converted for
    /// the SALSA site at `start_time` with the current pointing math. Up to
    /// v1.5.43 that math left out precession, so for older observations the
    /// telescope was commanded ~0.3° from the value returned here (below the
    /// 0.1°-step rotors' practical accuracy and far inside the beam). This
    /// is the commanded direction, not a readback — a mechanically stuck
    /// telescope would still report it.
    pub fn horizontal(&self) -> Option<(f64, f64)> {
        let (az_deg, el_deg) = match self.coordinate_system.as_str() {
            "horizontal" | "sun" => (self.target_x, self.target_y),
            s if s.starts_with("gnss") => (self.target_x, self.target_y),
            "equatorial" => {
                let dir = horizontal_from_equatorial(
                    ONSALA_LOCATION,
                    self.start_time,
                    self.target_x.to_radians(),
                    self.target_y.to_radians(),
                );
                (dir.azimuth.to_degrees(), dir.elevation.to_degrees())
            }
            "galactic" => {
                let dir = horizontal_from_galactic(
                    ONSALA_LOCATION,
                    self.start_time,
                    self.target_x.to_radians(),
                    self.target_y.to_radians(),
                );
                (dir.azimuth.to_degrees(), dir.elevation.to_degrees())
            }
            _ => return None,
        };
        Some((
            (az_deg + self.az_offset_deg.unwrap_or(0.0)).rem_euclid(360.0),
            el_deg + self.el_offset_deg.unwrap_or(0.0),
        ))
    }

    /// The stored observation mode, `None` for rows from before V18.
    pub fn mode(&self) -> Option<ObservationMode> {
        match self.observation_mode.as_deref()? {
            // Stored with `{:?}`, see `create`.
            "FreqSwitched" => Some(ObservationMode::FreqSwitched),
            "Raw" => Some(ObservationMode::Raw),
            "Interferometry" => Some(ObservationMode::Interferometry),
            _ => None,
        }
    }

    /// The receiver and processing settings the observation was taken with,
    /// for the CSV and FITS headers. A setting that was not recorded (rows
    /// from before V18) is left out rather than given a placeholder that could
    /// be mistaken for a value.
    pub fn settings(&self) -> Vec<Setting> {
        let mut settings = Vec::new();
        let mut add = |label, text: String, fits| {
            settings.push(Setting { label, text, fits });
        };
        if let Some(mode) = &self.observation_mode {
            add(
                "Observation mode",
                mode.clone(),
                Some(Keyword::text("OBSMODE", mode, "observation mode")),
            );
        }
        if let Some(v) = self.center_freq_hz {
            add(
                "Center frequency",
                format!("{:.6} MHz", v / 1e6),
                Some(Keyword::float("OBSFREQ", v, "centre frequency (Hz)")),
            );
        }
        // Only meaningful when switching: raw mode stores the form's default
        // reference frequency, which the receiver never tuned to.
        if let Some(v) = self.ref_freq_hz
            && self.mode() == Some(ObservationMode::FreqSwitched)
        {
            add(
                "Reference frequency",
                format!("{:.6} MHz", v / 1e6),
                Some(Keyword::float(
                    "FSWFREQ",
                    v,
                    "freq-switching reference frequency (Hz)",
                )),
            );
        }
        if let Some(v) = self.bandwidth_hz {
            add(
                "Bandwidth",
                format!("{:.4} MHz", v / 1e6),
                Some(Keyword::float("BANDWID", v, "bandwidth (Hz)")),
            );
        }
        if let Some(v) = self.spectral_channels {
            add("Spectral channels", v.to_string(), None);
        }
        if let Some(v) = self.gain_db {
            add(
                "Receiver gain",
                format!("{v:.1} dB"),
                Some(Keyword::float("RXGAIN", v, "receiver gain, nominal (dB)")),
            );
        }
        if let Some(v) = self.rfi_filter {
            add(
                "RFI filter",
                if v { "on" } else { "off" }.to_string(),
                Some(Keyword::logical("RFIFILT", v, "RFI spike filter applied")),
            );
        }
        if let Some(v) = self.tsys_k {
            add(
                "System temperature",
                format!("{v:.1} K"),
                Some(Keyword::float(
                    "TSYS",
                    v,
                    "Tsys used to scale to kelvin (K)",
                )),
            );
        }
        // Stored only when non-zero.
        if let Some(v) = self.az_offset_deg {
            add(
                "Azimuth offset",
                format!("{v:.2} deg"),
                Some(Keyword::float(
                    "AZOFFSET",
                    v,
                    "pointing offset in azimuth (deg)",
                )),
            );
        }
        if let Some(v) = self.el_offset_deg {
            add(
                "Elevation offset",
                format!("{v:.2} deg"),
                Some(Keyword::float(
                    "ELOFFSET",
                    v,
                    "pointing offset in elevation (deg)",
                )),
            );
        }
        if let Some(v) = &self.salsa_version {
            add(
                "SALSA version",
                v.clone(),
                Some(Keyword::text(
                    "CREATOR",
                    &format!("SALSA {v}"),
                    "software that recorded the data",
                )),
            );
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn observation(coordinate_system: &str, target_x: f64, target_y: f64) -> Observation {
        Observation {
            id: 1,
            user_id: 1,
            telescope_id: "test".to_string(),
            start_time: Utc.with_ymd_and_hms(2026, 7, 12, 12, 0, 0).unwrap(),
            coordinate_system: coordinate_system.to_string(),
            target_x,
            target_y,
            integration_time_secs: 60.0,
            frequencies_json: "[]".to_string(),
            amplitudes_json: "[]".to_string(),
            vlsr_correction_mps: None,
            az_offset_deg: None,
            el_offset_deg: None,
            gain_db: None,
            center_freq_hz: None,
            ref_freq_hz: None,
            bandwidth_hz: None,
            spectral_channels: None,
            observation_mode: None,
            rfi_filter: None,
            salsa_version: None,
            tsys_k: None,
        }
    }

    #[test]
    fn galactic_horizontal_matches_pointing_math() {
        let obs = observation("galactic", 140.0, 0.0);
        let dir =
            horizontal_from_galactic(ONSALA_LOCATION, obs.start_time, 140.0_f64.to_radians(), 0.0);
        let (az, el) = obs.horizontal().unwrap();
        assert!((az - dir.azimuth.to_degrees()).abs() < 1e-9);
        assert!((el - dir.elevation.to_degrees()).abs() < 1e-9);
    }

    #[test]
    fn horizontal_targets_pass_through_and_apply_offsets() {
        let mut obs = observation("sun", 180.0, 45.0);
        obs.az_offset_deg = Some(1.5);
        obs.el_offset_deg = Some(-0.5);
        assert_eq!(obs.horizontal(), Some((181.5, 44.5)));
    }

    #[test]
    fn azimuth_wraps_around_north() {
        let mut obs = observation("horizontal", 359.0, 30.0);
        obs.az_offset_deg = Some(2.0);
        let (az, _) = obs.horizontal().unwrap();
        assert!((az - 1.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn satellites_are_one_filter_choice() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::database::apply_migrations(&mut connection).unwrap();
        let db = Arc::new(Mutex::new(connection));
        let user = User::create_from_external(db.clone(), "Anna".into(), "github".into(), "gh-1")
            .await
            .unwrap();
        for coord in ["galactic", "gnss:GPS BIII-6", "gnss:GSAT0101", "sun"] {
            db.lock()
                .await
                .execute(
                    "INSERT INTO observation (user_id, telescope_id, start_time, coordinate_system,
                     target_x, target_y, integration_time_secs, frequencies_json, amplitudes_json)
                     VALUES (?1, 'test', 0, ?2, 0, 0, 60, '[]', '[]')",
                    rusqlite::params![user.id, coord],
                )
                .unwrap();
        }
        let (_, coords) = Observation::filter_options(db.clone(), Some(user.id))
            .await
            .unwrap();
        assert_eq!(coords, ["galactic", "gnss", "sun"]);
        let filter = ObservationFilter {
            coordinate_system: Some(GNSS.to_string()),
            ..Default::default()
        };
        assert_eq!(
            Observation::count(db.clone(), Some(user.id), &filter)
                .await
                .unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn version_and_tsys_are_saved_tsys_only_when_switched() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::database::apply_migrations(&mut connection).unwrap();
        let db = Arc::new(Mutex::new(connection));
        let user = User::create_from_external(db.clone(), "Anna".into(), "github".into(), "gh-1")
            .await
            .unwrap();
        for mode in [ObservationMode::FreqSwitched, ObservationMode::Raw] {
            let receiver = ReceiverConfiguration {
                mode,
                ..Default::default()
            };
            Observation::create(
                db.clone(),
                &user,
                "torre",
                Utc::now(),
                "galactic",
                140.0,
                0.0,
                60.0,
                "[]",
                "[]",
                None,
                None,
                None,
                &receiver,
                Some(300.0),
            )
            .await
            .unwrap();
        }
        for (id, tsys) in [(1, Some(300.0)), (2, None)] {
            let obs = Observation::fetch_one(db.clone(), id, None)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                obs.salsa_version.as_deref(),
                Some(env!("CARGO_PKG_VERSION"))
            );
            assert_eq!(obs.tsys_k, tsys, "observation {id}");
        }
    }

    #[tokio::test]
    async fn filter_options_are_per_user_unless_all() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::database::apply_migrations(&mut connection).unwrap();
        let db = Arc::new(Mutex::new(connection));
        let anna = User::create_from_external(db.clone(), "Anna".into(), "github".into(), "gh-1")
            .await
            .unwrap();
        let bo = User::create_from_external(db.clone(), "Bo".into(), "github".into(), "gh-2")
            .await
            .unwrap();
        for (user_id, telescope, coord) in [(anna.id, "brage", "sun"), (bo.id, "vale", "galactic")]
        {
            db.lock()
                .await
                .execute(
                    "INSERT INTO observation (user_id, telescope_id, start_time, coordinate_system,
                     target_x, target_y, integration_time_secs, frequencies_json, amplitudes_json)
                     VALUES (?1, ?2, 0, ?3, 0, 0, 60, '[]', '[]')",
                    rusqlite::params![user_id, telescope, coord],
                )
                .unwrap();
        }
        let (telescopes, coords) = Observation::filter_options(db.clone(), Some(anna.id))
            .await
            .unwrap();
        assert_eq!(
            (telescopes, coords),
            (vec!["brage".into()], vec!["sun".into()])
        );
        let (telescopes, coords) = Observation::filter_options(db.clone(), None).await.unwrap();
        assert_eq!(telescopes, ["brage", "vale"]);
        assert_eq!(coords, ["galactic", "sun"]);
    }

    #[test]
    fn per_user_filter_options_use_the_user_index() {
        let mut connection = Connection::open_in_memory().unwrap();
        crate::database::apply_migrations(&mut connection).unwrap();
        for column in ["telescope_id", "coordinate_system"] {
            let sql = format!("EXPLAIN QUERY PLAN {}", filter_options_sql(column, true));
            let mut stmt = connection.prepare(&sql).unwrap();
            let plan: Vec<String> = stmt
                .query_map([1], |row| row.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(
                plan.iter()
                    .any(|p| p.contains("idx_observation_user_start")),
                "{column}: {plan:?}"
            );
        }
    }

    #[test]
    fn gnss_and_unknown_systems() {
        assert_eq!(
            observation("gnss:GPS BIII-6", 120.0, 60.0).horizontal(),
            Some((120.0, 60.0))
        );
        assert_eq!(observation("stow", 0.0, 0.0).horizontal(), None);
    }

    fn switched_observation() -> Observation {
        let mut obs = observation("galactic", 140.0, 0.0);
        obs.observation_mode = Some("FreqSwitched".to_string());
        obs.center_freq_hz = Some(1.4204e9);
        obs.ref_freq_hz = Some(1.4179e9);
        obs.bandwidth_hz = Some(2.5e6);
        obs.spectral_channels = Some(512);
        obs.gain_db = Some(60.0);
        obs.rfi_filter = Some(true);
        obs
    }

    #[test]
    fn settings_carry_csv_text_and_fits_keywords() {
        let settings = switched_observation().settings();
        let csv: Vec<String> = settings
            .iter()
            .map(|s| format!("{}: {}", s.label, s.text))
            .collect();
        assert_eq!(
            csv,
            [
                "Observation mode: FreqSwitched",
                "Center frequency: 1420.400000 MHz",
                "Reference frequency: 1417.900000 MHz",
                "Bandwidth: 2.5000 MHz",
                "Spectral channels: 512",
                "Receiver gain: 60.0 dB",
                "RFI filter: on",
            ]
        );
        let keys: Vec<&str> = settings
            .iter()
            .filter_map(|s| s.fits.as_ref().map(|k| k.key))
            .collect();
        assert_eq!(
            keys,
            [
                "OBSMODE", "OBSFREQ", "FSWFREQ", "BANDWID", "RXGAIN", "RFIFILT"
            ]
        );
    }

    #[test]
    fn raw_mode_has_no_reference_frequency() {
        let mut obs = switched_observation();
        obs.observation_mode = Some("Raw".to_string());
        assert!(
            obs.settings()
                .iter()
                .all(|s| s.label != "Reference frequency")
        );
    }

    #[test]
    fn offsets_are_settings_and_old_rows_have_none() {
        let mut obs = observation("galactic", 140.0, 0.0);
        assert!(obs.settings().is_empty());
        obs.az_offset_deg = Some(1.5);
        obs.el_offset_deg = Some(-0.25);
        let text: Vec<String> = obs.settings().into_iter().map(|s| s.text).collect();
        assert_eq!(text, ["1.50 deg", "-0.25 deg"]);
    }
}
