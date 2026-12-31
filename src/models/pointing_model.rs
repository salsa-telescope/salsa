//! Pointing models: the difference between a direction in the sky and the
//! position the rotor controller has to be sent to for the beam to end up
//! there. Measured with navigation satellites; see `/technical/pointing`.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row};
use tokio::sync::Mutex;

use crate::coords::{Direction, refraction};
use crate::error::InternalError;

/// The four coefficients of a pointing model, in degrees.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PointingCoefficients {
    /// Added to the azimuth sent to the controller.
    pub az_offset_deg: f64,
    /// Added to the elevation sent to the controller.
    pub el_offset_deg: f64,
    /// Lean of the azimuth axis towards north (negative: south).
    pub tilt_north_deg: f64,
    /// Lean of the azimuth axis towards east (negative: west).
    pub tilt_east_deg: f64,
}

/// The azimuth part of a tilt grows without bound towards the zenith. Within
/// about 3° of it, use the value at 3° instead.
const MIN_COS_ELEVATION: f64 = 0.05;

impl PointingCoefficients {
    /// What to add to a direction, as (azimuth, elevation) in radians.
    pub fn correction(&self, direction: Direction) -> (f64, f64) {
        let (az, el) = (direction.azimuth, direction.elevation);
        let north = self.tilt_north_deg.to_radians();
        let east = self.tilt_east_deg.to_radians();
        let cos_el = if el.cos().abs() < MIN_COS_ELEVATION {
            MIN_COS_ELEVATION.copysign(el.cos())
        } else {
            el.cos()
        };
        let across = (north * az.sin() - east * az.cos()) * el.sin();
        (
            self.az_offset_deg.to_radians() + across / cos_el,
            self.el_offset_deg.to_radians() + north * az.cos() + east * az.sin(),
        )
    }
}

/// Total correction for a direction: atmospheric refraction, which applies
/// with or without a model, and the model itself.
fn total_correction(model: Option<&PointingCoefficients>, direction: Direction) -> (f64, f64) {
    let (az, el) = model.map_or((0.0, 0.0), |m| m.correction(direction));
    (az, el + refraction(direction.elevation))
}

fn shifted(direction: Direction, az: f64, el: f64) -> Direction {
    Direction {
        azimuth: (direction.azimuth + az).rem_euclid(std::f64::consts::TAU),
        elevation: direction.elevation + el,
    }
}

/// The controller position that points the beam at `sky`.
pub fn controller_from_sky(model: Option<&PointingCoefficients>, sky: Direction) -> Direction {
    let (az, el) = total_correction(model, sky);
    shifted(sky, az, el)
}

/// The direction in the sky for a position reported by the controller. The
/// correction is evaluated at the reported position rather than at the sky
/// direction, which changes the result by less than 0.05° below 60°
/// elevation. While tracking, the tracker uses the exact correction instead.
pub fn sky_from_controller(
    model: Option<&PointingCoefficients>,
    controller: Direction,
) -> Direction {
    let (az, el) = total_correction(model, controller);
    shifted(controller, -az, -el)
}

/// A stored pointing model.
#[derive(Clone, Debug, PartialEq)]
pub struct PointingModel {
    pub valid_from: DateTime<Utc>,
    pub coefficients: PointingCoefficients,
    pub accuracy_deg: Option<f64>,
    pub note: String,
    pub needs_check: bool,
}

const COLUMNS: &str = "valid_from, az_offset_deg, el_offset_deg, tilt_north_deg, \
                       tilt_east_deg, accuracy_deg, note, needs_check";

impl PointingModel {
    fn from_row(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            valid_from: DateTime::from_timestamp(row.get(0)?, 0).unwrap_or_default(),
            coefficients: PointingCoefficients {
                az_offset_deg: row.get(1)?,
                el_offset_deg: row.get(2)?,
                tilt_north_deg: row.get(3)?,
                tilt_east_deg: row.get(4)?,
            },
            accuracy_deg: row.get(5)?,
            note: row.get(6)?,
            needs_check: row.get(7)?,
        })
    }

    /// Every model of a telescope, the one in use first.
    pub async fn fetch_history(
        connection: Arc<Mutex<Connection>>,
        telescope_id: &str,
    ) -> Result<Vec<Self>, InternalError> {
        let conn = connection.lock().await;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM pointing_model WHERE telescope_id = ?1 \
             ORDER BY valid_from DESC, id DESC"
        ))?;
        let rows = stmt
            .query_map([telescope_id], Self::from_row)
            .map_err(|err| InternalError::new(format!("Failed to query pointing models: {err}")))?;
        let mut models = Vec::new();
        for row in rows {
            models.push(row?);
        }
        Ok(models)
    }

    /// The model that was in use at `when`, if any.
    pub async fn fetch_at(
        connection: Arc<Mutex<Connection>>,
        telescope_id: &str,
        when: DateTime<Utc>,
    ) -> Result<Option<Self>, InternalError> {
        let conn = connection.lock().await;
        conn.query_row(
            &format!(
                "SELECT {COLUMNS} FROM pointing_model \
                 WHERE telescope_id = ?1 AND valid_from <= ?2 \
                 ORDER BY valid_from DESC, id DESC LIMIT 1"
            ),
            rusqlite::params![telescope_id, when.timestamp()],
            Self::from_row,
        )
        .optional()
        .map_err(|err| InternalError::new(format!("Failed to query pointing model: {err}")))
    }

    pub async fn insert(
        &self,
        connection: Arc<Mutex<Connection>>,
        telescope_id: &str,
    ) -> Result<(), InternalError> {
        let conn = connection.lock().await;
        conn.execute(
            &format!(
                "INSERT INTO pointing_model (telescope_id, {COLUMNS}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
            ),
            rusqlite::params![
                telescope_id,
                self.valid_from.timestamp(),
                self.coefficients.az_offset_deg,
                self.coefficients.el_offset_deg,
                self.coefficients.tilt_north_deg,
                self.coefficients.tilt_east_deg,
                self.accuracy_deg,
                self.note,
                self.needs_check,
            ],
        )
        .map_err(|err| InternalError::new(format!("Failed to store pointing model: {err}")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn deg(az: f64, el: f64) -> Direction {
        Direction {
            azimuth: az.to_radians(),
            elevation: el.to_radians(),
        }
    }

    fn tilted_north(tilt: f64) -> PointingCoefficients {
        PointingCoefficients {
            tilt_north_deg: tilt,
            ..Default::default()
        }
    }

    /// A small tilt is a rotation of the whole sky about a horizontal axis,
    /// so compare with that rotation done exactly.
    #[test]
    fn tilt_matches_an_exact_rotation() {
        let tilt = 0.5_f64;
        for (az, el) in [(0.0, 30.0), (90.0, 45.0), (200.0, 60.0), (310.0, 10.0)] {
            let sky = deg(az, el);
            let (daz, del) = tilted_north(tilt).correction(sky);
            // Components of the direction towards east, north and up.
            let (e, n, u) = (
                sky.elevation.cos() * sky.azimuth.sin(),
                sky.elevation.cos() * sky.azimuth.cos(),
                sky.elevation.sin(),
            );
            // Seen from a mount leaning north, the northern sky is higher.
            let (s, c) = tilt.to_radians().sin_cos();
            let (n, u) = (n * c - u * s, u * c + n * s);
            let exact_az = e.atan2(n);
            let turn = std::f64::consts::PI;
            let exact_daz = (exact_az - sky.azimuth + turn).rem_euclid(2.0 * turn) - turn;
            let exact_del = u.asin() - sky.elevation;
            assert!(
                (daz - exact_daz).to_degrees().abs() < 0.02,
                "az at {az}/{el}"
            );
            assert!(
                (del - exact_del).to_degrees().abs() < 0.02,
                "el at {az}/{el}"
            );
        }
    }

    #[test]
    fn correction_stays_finite_at_the_zenith() {
        let (daz, _) = tilted_north(1.0).correction(deg(90.0, 90.0));
        assert!(daz.to_degrees().abs() <= 20.1, "{}", daz.to_degrees());
    }

    #[test]
    fn controller_and_sky_are_inverse() {
        let model = PointingCoefficients {
            az_offset_deg: -1.2,
            el_offset_deg: -0.5,
            tilt_north_deg: 0.8,
            tilt_east_deg: 0.3,
        };
        for (az, el) in [(0.5, 20.0), (120.0, 40.0), (359.0, 60.0)] {
            let back =
                sky_from_controller(Some(&model), controller_from_sky(Some(&model), deg(az, el)));
            assert!((back.azimuth.to_degrees() - az).abs() < 0.1);
            assert!((back.elevation.to_degrees() - el).abs() < 0.05);
        }
    }

    #[tokio::test]
    async fn newest_model_is_used_and_older_times_find_the_older_one() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::database::apply_migrations(&mut conn).unwrap();
        let conn = Arc::new(Mutex::new(conn));
        let t0 = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let model = |days: i64, tilt: f64| PointingModel {
            valid_from: t0 + Duration::days(days),
            coefficients: tilted_north(tilt),
            accuracy_deg: None,
            note: String::new(),
            needs_check: false,
        };
        let (first, second) = (model(0, 0.1), model(10, 0.2));
        first.insert(conn.clone(), "vale").await.unwrap();
        second.insert(conn.clone(), "vale").await.unwrap();
        model(20, 0.9).insert(conn.clone(), "torre").await.unwrap();

        let at = |days: i64| {
            let conn = conn.clone();
            async move {
                PointingModel::fetch_at(conn, "vale", t0 + Duration::days(days))
                    .await
                    .unwrap()
            }
        };
        assert_eq!(at(-1).await, None);
        assert_eq!(at(5).await, Some(first.clone()));
        assert_eq!(at(30).await, Some(second.clone()));
        let history = PointingModel::fetch_history(conn.clone(), "vale")
            .await
            .unwrap();
        assert_eq!(history, vec![second, first]);
    }
}
