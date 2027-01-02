//! What stands in the way near the horizon, seen from each telescope.

use crate::coords::{Direction, PRACTICAL_ELEVATION_LIMIT_DEG};
use crate::i18n::Language;
use i18n_embed_fl::fl;

/// How near an obstacle the telescope may point before a warning, in degrees
/// of azimuth and elevation. The pointing error is about half a degree, and
/// the large telescopes move.
const MARGIN_DEG: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Obstacle {
    Ottn,
    Otts,
    TwentyFiveMetre,
    Building,
    Hill,
}

/// An obstacle seen from one telescope: the azimuth range, clockwise and
/// possibly through north, and the elevation up to which it adds more than
/// 10 % noise.
struct Extent {
    obstacle: Obstacle,
    az_from_deg: f64,
    az_to_deg: f64,
    top_deg: f64,
}

const fn extent(obstacle: Obstacle, az_from_deg: f64, az_to_deg: f64, top_deg: f64) -> Extent {
    Extent {
        obstacle,
        az_from_deg,
        az_to_deg,
        top_deg,
    }
}

// Measured 31 December 2026 to 2 January 2027 (#336). The same numbers are in
// the table in assets/horizon.html and assets/horizon.sv.html.
const TORRE: [Extent; 5] = [
    extent(Obstacle::Ottn, 87.0, 101.0, 14.0),
    extent(Obstacle::Otts, 154.0, 170.0, 15.0),
    extent(Obstacle::TwentyFiveMetre, 210.0, 231.0, 24.0),
    extent(Obstacle::Building, 188.0, 207.0, 14.0),
    extent(Obstacle::Hill, 319.0, 28.0, 13.0),
];
const VALE: [Extent; 5] = [
    extent(Obstacle::Ottn, 65.0, 88.0, 18.0),
    extent(Obstacle::Otts, 160.0, 175.0, 25.0),
    extent(Obstacle::TwentyFiveMetre, 232.0, 250.0, 23.0),
    extent(Obstacle::Building, 268.0, 294.0, 13.0),
    extent(Obstacle::Hill, 325.0, 25.0, 12.0),
];
const BRAGE: [Extent; 4] = [
    extent(Obstacle::Ottn, 62.0, 82.0, 18.0),
    extent(Obstacle::Otts, 173.0, 193.0, 23.0),
    extent(Obstacle::TwentyFiveMetre, 233.0, 252.0, 18.0),
    extent(Obstacle::Hill, 325.0, 22.0, 10.0),
];

impl Extent {
    /// Degrees of azimuth outside the range, 0 inside it.
    fn azimuth_distance_deg(&self, az_deg: f64) -> f64 {
        let width = (self.az_to_deg - self.az_from_deg).rem_euclid(360.0);
        let past_start = (az_deg - self.az_from_deg).rem_euclid(360.0);
        if past_start <= width {
            0.0
        } else {
            (past_start - width).min(360.0 - past_start)
        }
    }
}

/// Why a spectrum taken in this direction may be disturbed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Disturbance {
    Obstacle(Obstacle),
    LowElevation,
}

/// The obstacle the telescope points at or close to, or else low elevation.
/// Telescopes without a measured horizon only get the latter.
pub fn disturbance(telescope_id: &str, direction: Direction) -> Option<Disturbance> {
    let extents: &[Extent] = match telescope_id {
        "torre" => &TORRE,
        "vale" => &VALE,
        "brage" => &BRAGE,
        _ => &[],
    };
    let az = direction.azimuth.to_degrees();
    let el = direction.elevation.to_degrees();
    extents
        .iter()
        .filter(|e| el <= e.top_deg + MARGIN_DEG)
        .map(|e| (e.azimuth_distance_deg(az), e.obstacle))
        .filter(|(distance, _)| *distance <= MARGIN_DEG)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, obstacle)| Disturbance::Obstacle(obstacle))
        .or((el < PRACTICAL_ELEVATION_LIMIT_DEG).then_some(Disturbance::LowElevation))
}

impl Obstacle {
    fn name(self, lang: Language) -> String {
        lang.t(match self {
            Obstacle::Ottn => "obstacle-ottn",
            Obstacle::Otts => "obstacle-otts",
            Obstacle::TwentyFiveMetre => "obstacle-25m",
            Obstacle::Building => "obstacle-building",
            Obstacle::Hill => "obstacle-hill",
        })
    }
}

impl Disturbance {
    /// Warning for a telescope that points there now.
    pub fn warning(self, lang: Language, direction: Direction) -> String {
        match self {
            Disturbance::Obstacle(obstacle) => {
                let obstacle = obstacle.name(lang);
                fl!(lang.loader(), "state-obstacle", obstacle = obstacle)
            }
            Disturbance::LowElevation => {
                let elevation = format!("{:.1}", direction.elevation.to_degrees());
                fl!(lang.loader(), "state-low-elevation", elevation = elevation)
            }
        }
    }

    /// Note for a spectrum that was taken there.
    pub fn note(self, lang: Language) -> String {
        match self {
            Disturbance::Obstacle(obstacle) => {
                let obstacle = obstacle.name(lang);
                fl!(lang.loader(), "obs-obstacle", obstacle = obstacle)
            }
            Disturbance::LowElevation => lang.t("obs-low-elevation"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(telescope: &str, az: f64, el: f64) -> Option<Disturbance> {
        disturbance(
            telescope,
            Direction {
                azimuth: az.to_radians(),
                elevation: el.to_radians(),
            },
        )
    }

    #[test]
    fn warns_within_the_margin_of_an_obstacle_above_the_common_limit() {
        let otts = Some(Disturbance::Obstacle(Obstacle::Otts));
        assert_eq!(at("vale", 167.0, 20.0), otts);
        assert_eq!(at("vale", 158.5, 26.5), otts);
        assert_eq!(at("vale", 176.5, 20.0), otts);
        assert_eq!(at("vale", 157.5, 20.0), None);
        assert_eq!(at("vale", 167.0, 27.5), None);
        // OTTS is lower seen from Torre.
        assert_eq!(at("torre", 162.0, 20.0), None);
    }

    #[test]
    fn the_hill_reaches_across_north() {
        let hill = Some(Disturbance::Obstacle(Obstacle::Hill));
        for az in [324.0, 340.0, 0.0, 10.0, 26.0, -5.0] {
            assert_eq!(at("vale", az, 10.0), hill, "azimuth {az}");
        }
        assert_eq!(at("vale", 30.0, 10.0), Some(Disturbance::LowElevation));
    }

    #[test]
    fn the_nearest_of_two_obstacles_is_named() {
        // Seen from Torre, the building ends at 207° and the 25 m telescope
        // starts at 210°.
        let named = |az| at("torre", az, 10.0);
        assert_eq!(
            named(208.0),
            Some(Disturbance::Obstacle(Obstacle::Building))
        );
        assert_eq!(
            named(209.0),
            Some(Disturbance::Obstacle(Obstacle::TwentyFiveMetre))
        );
    }

    #[test]
    fn other_telescopes_only_get_the_common_limit() {
        assert_eq!(at("fake1", 167.0, 20.0), None);
        assert_eq!(at("fake1", 167.0, 14.9), Some(Disturbance::LowElevation));
    }

    /// The numbers are written out in the documentation as well.
    #[test]
    fn the_horizon_pages_have_the_same_numbers() {
        for (file, up_to) in [("horizon.html", "up to"), ("horizon.sv.html", "till")] {
            let path = format!("{}/assets/{file}", env!("CARGO_MANIFEST_DIR"));
            let page = std::fs::read_to_string(path).unwrap();
            for e in TORRE.iter().chain(&VALE).chain(&BRAGE) {
                let cell = format!(
                    ">{}–{}°, {up_to} {}°<",
                    e.az_from_deg, e.az_to_deg, e.top_deg
                );
                assert!(page.contains(&cell), "{file} lacks {cell}");
            }
        }
    }
}
