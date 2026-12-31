use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sgp4::Elements;
use std::f64::consts::PI;

// Obliquity of the ecliptic, accurate to 1 arcmin per century from J2000
const EC: f64 = 0.40909260052;
// The generally accepted motion of the Sun in the LSR is that it is moving at a speed of about
// 20 km/s towards an “apex” that is rather close to the direction of Vega, with coordinates
// R.A. = 18 hr = 270 deg, and Dec. = 30 deg, for equinox B1900. Define this apex as ARA, ADE,
// precessed to J2000 (18h03m50.26s +30d00m16.8s, from astropy) like the target directions it is
// compared with. This is the LSRK frame of FITS and astropy.
const ARA: f64 = 270.959398 * PI / 180.0;
const ADE: f64 = 30.004677 * PI / 180.0;
// WGS84 ellipsoid: equatorial radius in km and eccentricity squared
const R_EARTH: f64 = 6378.137;
const E2_EARTH: f64 = 0.00669437999014;
const FULL_CIRCLE: f64 = 2.0 * PI;

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub struct Location {
    pub longitude: f64,
    pub latitude: f64,
}

/// Onsala Space Observatory, where all SALSA telescopes are co-located
/// (they are too close together to differ in az/el for any target).
/// The same values are used as defaults in config.toml.example.
pub const ONSALA_LOCATION: Location = Location {
    longitude: 11.9188 * PI / 180.0,
    latitude: 57.3934 * PI / 180.0,
};

/// Recommended lower elevation limit at the SALSA site: below this the
/// ground and surrounding buildings degrade the spectrum. Used as the
/// visibility-planner threshold and the low-elevation warning limit.
/// Mirrored in assets/observation_chart.js (archive view highlight) — update
/// that too when changing. The visibility planner reads this constant for
/// both its threshold line and the limit quoted in its intro text.
pub const PRACTICAL_ELEVATION_LIMIT_DEG: f64 = 15.0;

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub struct Direction {
    pub azimuth: f64,
    pub elevation: f64,
}

// Function to calculate satellite position for observe at given time
// from https://celestrak.org/columns/v02n02/
// satellite ECI xs,ys,zs in km
// observer geodetic lat,long in radians, el in km
pub fn horizontal_from_sat_eci(
    xs: f64,
    ys: f64,
    zs: f64,
    lat: f64,
    lon: f64,
    el: f64,
    when: DateTime<Utc>,
) -> (f64, f64) {
    // Calculate ECI coordinates of observer position
    let theta = (gmst(when) + lon) % FULL_CIRCLE;
    // Distance from the Earth's axis and height above the equatorial plane, on
    // the ellipsoid that geodetic latitudes refer to. A sphere puts the
    // observer about 25 km off: up to 0.07° for a navigation satellite.
    let n = R_EARTH / (1.0 - E2_EARTH * lat.sin().powi(2)).sqrt();
    let r = (n + el) * lat.cos();
    let xo = r * theta.cos();
    let yo = r * theta.sin();
    let zo = (n * (1.0 - E2_EARTH) + el) * lat.sin();
    // Form difference vector between satellite and observer
    let rx = xs - xo;
    let ry = ys - yo;
    let rz = zs - zo;
    // Rotate difference vector to topocentric system
    let top_s = lat.sin() * theta.cos() * rx + lat.sin() * theta.sin() * ry - lat.cos() * rz;
    let top_e = -theta.sin() * rx + theta.cos() * ry;
    let top_z = lat.cos() * theta.cos() * rx + lat.cos() * theta.sin() * ry + lat.sin() * rz;
    // Calculate az/el from topocentric vector
    // Use atan2 instead of celestrack tan logic:
    let az = (top_e).atan2(-top_s);
    // Ensure positive az
    let az = ((az % FULL_CIRCLE) + FULL_CIRCLE) % FULL_CIRCLE;
    let rg = (rx * rx + ry * ry + rz * rz).sqrt();
    let el = (top_z / rg).asin();
    (az, el)
}

/// Propagate a TLE to the given time and return az/el for the observer location.
/// Returns None if the TLE cannot be propagated (e.g. too far from epoch).
pub fn horizontal_from_elements(
    elements: &Elements,
    location: Location,
    when: DateTime<Utc>,
) -> Option<Direction> {
    let minutes = elements
        .datetime_to_minutes_since_epoch(&when.naive_utc())
        .ok()?;
    let constants = sgp4::Constants::from_elements(elements).ok()?;
    let prediction = constants.propagate(minutes).ok()?;
    let [xs, ys, zs] = prediction.position;
    let (az, el) =
        horizontal_from_sat_eci(xs, ys, zs, location.latitude, location.longitude, 0.0, when);
    Some(Direction {
        azimuth: az,
        elevation: el,
    })
}

/// How much higher than its true position a source appears because the
/// atmosphere bends its radiation. Bennett/Sæmundsson formula (Meeus,
/// Astronomical Algorithms, ch. 16), for visible light; radio waves are bent
/// slightly more in humid air, a difference of about 0.01° at 10° elevation.
/// Input is the true elevation, all in radians. Past the zenith the sign
/// flips, since the source is still lifted towards it.
pub fn refraction(elevation: f64) -> f64 {
    let past_zenith = elevation > PI / 2.0;
    let el = if past_zenith {
        PI - elevation
    } else {
        elevation
    }
    .to_degrees()
    .max(-1.0);
    let lift = (1.02 / 60.0 / (el + 10.3 / (el + 5.11)).to_radians().tan())
        .to_radians()
        .max(0.0);
    if past_zenith { -lift } else { lift }
}

fn julian_day(when: DateTime<Utc>) -> f64 {
    // Calculate decimal julian day for specified date. We can simplify
    // since we do not need to cover dates in the past, only the future!
    // From https://aa.usno.navy.mil/data/JulianDate we get that for
    // A.D. 2000 January 1 	12:00:00.0 correspond to julian day 2451545.0.
    // Calculate difference to this date
    let jdref = Utc.with_ymd_and_hms(2000, 1, 1, 12, 0, 0).unwrap();
    let diff = when.signed_duration_since(jdref);
    // Need f64 for precision
    2451545.0 + (diff.num_milliseconds() as f64 / (24.0 * 60.0 * 60.0 * 1000.0))
}

fn gmst(when: DateTime<Utc>) -> f64 {
    // Algoritm from https://aa.usno.navy.mil/faq/GAST
    let jd = julian_day(when);
    let jd0 = jd.floor() + 0.5;
    let h = (jd - jd0) * 24.0;
    let dtt = jd - 2451545.0;
    let dut = jd0 - 2451545.0;
    let t = dtt / 36525.0;
    let gmst = (6.697375 + 0.065709824279 * dut + 1.0027379 * h + 0.0000258 * t * t) % 24.0;
    // return GMST in radians
    gmst * PI / 12.0
}

/// Precess J2000 mean equatorial coordinates to the mean equator and
/// equinox of `when`, with the IAU 1976 angles and the rigorous formula
/// (Meeus, Astronomical Algorithms, ch. 21). Input and output in radians.
/// Nutation (≤ 17″), aberration (≈ 20″) and the ICRS frame bias are left
/// out: together well under 0.01°.
fn precess_from_j2000(ra: f64, dec: f64, when: DateTime<Utc>) -> (f64, f64) {
    let t = (julian_day(when) - 2451545.0) / 36525.0;
    let arcsec = |x: f64| (x / 3600.0).to_radians();
    let zeta = arcsec(2306.2181 * t + 0.30188 * t * t + 0.017998 * t * t * t);
    let z = arcsec(2306.2181 * t + 1.09468 * t * t + 0.018203 * t * t * t);
    let theta = arcsec(2004.3109 * t - 0.42665 * t * t - 0.041833 * t * t * t);
    let a = dec.cos() * (ra + zeta).sin();
    let b = theta.cos() * dec.cos() * (ra + zeta).cos() - theta.sin() * dec.sin();
    let c = theta.sin() * dec.cos() * (ra + zeta).cos() + theta.cos() * dec.sin();
    let ra = (a.atan2(b) + z).rem_euclid(FULL_CIRCLE);
    (ra, c.asin())
}

/// Convert J2000 (ICRS) equatorial coordinates to horizontal coordinates:
/// precesses them to the equinox of `when` first.
/// # Arguments
/// * `location` - Location struct with latitude and longitude
/// * `ra` - J2000 right ascension in radians
/// * `dec` - J2000 declination in radians
/// # Returns
/// * `Direction` struct with azimuth and elevation
pub fn horizontal_from_equatorial(
    location: Location,
    when: DateTime<Utc>,
    ra: f64,
    dec: f64,
) -> Direction {
    let (ra, dec) = precess_from_j2000(ra, dec, when);
    horizontal_from_equatorial_of_date(location, when, ra, dec)
}

/// Convert equatorial coordinates of the mean equinox of `when` (as the
/// Sun's position is computed) to horizontal coordinates. Input in radians.
fn horizontal_from_equatorial_of_date(
    location: Location,
    when: DateTime<Utc>,
    ra: f64,
    dec: f64,
) -> Direction {
    // Get antenna position
    let lon = location.longitude;
    let lat = location.latitude;

    // Equatorial to Horizontal conversion from https://aa.usno.navy.mil/faq/alt_az
    let lha = (gmst(when) - ra).to_radians() * (15.0 * 12.0 / PI) + lon;
    let el = (lha.cos() * dec.cos() * lat.cos() + dec.sin() * lat.sin()).asin();
    let az = (-lha.sin()).atan2(dec.tan() * lat.cos() - lat.sin() * lha.cos());

    // Ensure positive az
    let az = ((az % FULL_CIRCLE) + FULL_CIRCLE) % FULL_CIRCLE;

    Direction {
        azimuth: az,
        elevation: el,
    }
}

fn equatorial_from_galactic(l: f64, b: f64) -> (f64, f64) {
    // Assume input in radians

    // Calculation from https://physics.stackexchange.com/questions/88663/converting-between-galactic-and-ecliptic-coordinates
    let ra_ngp: f64 = 192.85948_f64.to_radians(); // R.A. North Galactic Pole
    let dec_ngp: f64 = 27.12825_f64.to_radians(); // Declination North Galactic Pole
    let l_ncp: f64 = 122.93192_f64.to_radians(); // Galactic Longitude North Celestial Pole
    // Declination is straight forward from link above
    let dec = (dec_ngp.sin() * b.sin() + dec_ngp.cos() * b.cos() * (l_ncp - l).cos()).asin();
    // To get one equation for R.A., divide the two equations on link above we get
    // tan(ra-ra_ngp) on left side and long thing on right sida. Use atan2 to recover
    // ra-ra_ngp, and then get ra.
    let ra = (b.cos() * (l_ncp - l).sin())
        .atan2(dec_ngp.cos() * b.sin() - dec_ngp.sin() * b.cos() * (l_ncp - l).cos())
        + ra_ngp;
    (ra, dec)
}

pub fn horizontal_from_galactic(
    location: Location,
    when: DateTime<Utc>,
    l: f64,
    b: f64,
) -> Direction {
    // First convert galactic to J2000 equatorial, then to horizontal
    let (ra, dec) = equatorial_from_galactic(l, b);
    horizontal_from_equatorial(location, when, ra, dec)
}

fn ecliptic_from_equatorial(ra: f64, dec: f64) -> (f64, f64) {
    // From javascript code behind calculations at https://frostydrew.org/utilities.dc/convert/tool-eq_coordinates/
    // atan2, not atan: atan only returns -90°..90°, which put targets with
    // R.A. between 6h and 18h 180° off and flipped the sign of the Earth's
    // orbital term in the VLSR correction.
    let l = (ra.sin() * EC.cos() + dec.tan() * EC.sin()).atan2(ra.cos());
    let b = (dec.sin() * EC.cos() - dec.cos() * EC.sin() * ra.sin()).asin();
    (l, b)
}

//fn ecliptic_from_galactic(gl: f64, gb: f64) -> (f64, f64) {
//    let (ra, dec) = equatorial_from_galactic(gl, gb);
//    let (l, b) = ecliptic_from_equatorial(ra, dec);
//    (l, b)
//}

fn ecliptic_from_sun(when: DateTime<Utc>) -> (f64, f64) {
    // Algorithm from https://aa.usno.navy.mil/faq/sun_approx
    // for computing the Sun's angular coordinates to an accuracy of about 1 arcminute within two centuries of 2000
    let d = julian_day(when) - 2451545.0;
    //Mean anomaly of the Sun:
    let g = (357.529 + 0.98560028 * d) % 360.0;
    //Mean longitude of the Sun:
    let q = (280.459 + 0.98564736 * d) % 360.0;
    // Geocentric apparent ecliptic longitude of the Sun (adjusted for aberration):
    let l = (q + 1.915 * g.to_radians().sin() + 0.020 * (2.0 * g).to_radians().sin()) % 360.0;
    // where all the constants (therefore g, q, and L) are in degrees.
    // It may be necessary or desirable to reduce g, q, and L to the range 0° to 360°.
    //The Sun's ecliptic latitude, b, can be approximated by b=0.
    let b = 0.0;
    // return in radians
    (l.to_radians(), b)
}

fn equatorial_from_sun(when: DateTime<Utc>) -> (f64, f64) {
    // Algorithm from https://aa.usno.navy.mil/faq/sun_approx
    // for computing the Sun's angular coordinates to an accuracy of about 1 arcminute within two centuries of 2000
    let (l, _b) = ecliptic_from_sun(when);
    let d = julian_day(when) - 2451545.0;
    //First compute the mean obliquity of the ecliptic:
    let e = (23.439 - 0.00000036 * d).to_radians();
    let ra = (e.cos() * l.sin()).atan2(l.cos());
    let dec = (e.sin() * l.sin()).asin();
    (ra, dec)
}

pub fn horizontal_from_sun(location: Location, when: DateTime<Utc>) -> Direction {
    // Already of date: must not be precessed again.
    let (ra, dec) = equatorial_from_sun(when);
    horizontal_from_equatorial_of_date(location, when, ra, dec)
}

/// The Sun's motion relative to the LSR, projected on a J2000 direction (in
/// radians): dot product of target & apex vectors, in km/s.
fn solar_motion_towards(ra: f64, dec: f64) -> f64 {
    20.0 * (ARA.cos() * ADE.cos() * ra.cos() * dec.cos()
        + ARA.sin() * ADE.cos() * ra.sin() * dec.cos()
        + ADE.sin() * dec.sin())
}

pub fn vlsrcorr_from_galactic(l: f64, b: f64, when: DateTime<Utc>) -> f64 {
    // From http://web.mit.edu/8.13/www/srt_software/vlsr.pdf

    // Target direction in equatorial coordinates
    let (ra, dec) = equatorial_from_galactic(l, b);

    let vsun = solar_motion_towards(ra, dec);

    // Target direction in ecliptic coordinates of date, to compare with the
    // Sun's longitude of date below (obliquity change since J2000 is negligible)
    let (ra_date, dec_date) = precess_from_j2000(ra, dec, when);
    let (tl, tb) = ecliptic_from_equatorial(ra_date, dec_date);

    // Sun direction in ecliptic coordinates
    let (sl, _sb) = ecliptic_from_sun(when);

    // Calculate correction due to earth movement relative to the Sun, in km/s
    let vorb = 30.0 * tb.cos() * (sl - tl).sin();

    // return total correction in m/s
    1e3 * (vsun + vorb)
}

#[cfg(test)]
mod test {
    use chrono::Duration;

    use super::*;

    macro_rules! assert_similar {
        ($left:expr, $right:expr, $precision: expr) => {
            assert!(
                ($left - $right).abs() < $precision,
                "expected {} = {}",
                $left,
                $right,
            );
        };
    }

    #[test]
    fn test_julian_day() {
        // Test that we get the correct julian day for a given date
        let jdref = Utc.with_ymd_and_hms(2000, 1, 1, 12, 0, 0).unwrap();
        let expected_jd = 2451545.0;
        assert_similar!(julian_day(jdref), expected_jd, 1e-6);
        assert_similar!(
            julian_day(jdref + Duration::days(1)),
            expected_jd + 1.0,
            1e-6
        );
        assert_similar!(
            julian_day(jdref + Duration::days(365)),
            expected_jd + 365.0,
            1e-6
        );
    }

    #[test]
    fn test_horizontal_from_sun() {
        // Test that we get the correct horizontal position for the Sun
        // given specific location and time
        let jdref = Utc.with_ymd_and_hms(2023, 4, 4, 12, 0, 0).unwrap();
        // Use SALSA Onsala location
        let locref = Location {
            longitude: 0.20802143022,
            latitude: 1.00170457462,
        };
        let dir = horizontal_from_sun(locref, jdref);
        // Expected horizontal coordinates in radians
        let expected_az = 3.386904823113701;
        let expected_el = 0.6557470215389855;
        assert_similar!(dir.azimuth, expected_az, 1e-6);
        assert_similar!(dir.elevation, expected_el, 1e-6);
    }

    #[test]
    fn test_precess_from_j2000() {
        // Meeus, Astronomical Algorithms, example 21.b: θ Persei (J2000,
        // proper motion applied) precessed to 2028 Nov 13.19 TD
        // (JD 2462088.69): α = 2h46m11.331s, δ = +49°20′54.54″.
        let when = Utc.with_ymd_and_hms(2000, 1, 1, 12, 0, 0).unwrap()
            + Duration::milliseconds((10543.69 * 86_400_000.0) as i64);
        let ra0: f64 = (2.0 + 44.0 / 60.0 + 12.975 / 3600.0) * 15.0;
        let dec0: f64 = 49.0 + 13.0 / 60.0 + 39.90 / 3600.0;
        let (ra, dec) = precess_from_j2000(ra0.to_radians(), dec0.to_radians(), when);
        let expected_ra = (2.0 + 46.0 / 60.0 + 11.331 / 3600.0) * 15.0;
        let expected_dec = 49.0 + 20.0 / 60.0 + 54.54 / 3600.0;
        // 0.1″ in both
        assert_similar!(ra.to_degrees(), expected_ra, 3e-5);
        assert_similar!(dec.to_degrees(), expected_dec, 3e-5);
    }

    #[test]
    fn test_galactic_pointing_is_precessed() {
        // A pointing reported from Torre on 2026-12-15 20:49:40 CET:
        // l = 150°, b = -4°, El ≈ 73.9°. Before precession was applied,
        // SALSA's az/el was +0.96° / +0.20° off an astropy calculation, which
        // matched to 0.01° when the J2000 coordinates were used as of date.
        let when = Utc.with_ymd_and_hms(2026, 12, 15, 19, 49, 40).unwrap();
        let (l, b) = (150.0_f64.to_radians(), (-4.0_f64).to_radians());
        let new = horizontal_from_galactic(ONSALA_LOCATION, when, l, b);
        let (ra, dec) = equatorial_from_galactic(l, b);
        let old = horizontal_from_equatorial_of_date(ONSALA_LOCATION, when, ra, dec);
        assert_similar!(new.elevation.to_degrees(), 73.9, 0.1);
        assert_similar!((old.azimuth - new.azimuth).to_degrees(), 0.96, 0.03);
        assert_similar!((old.elevation - new.elevation).to_degrees(), 0.20, 0.03);
    }

    #[test]
    fn test_solar_motion_matches_lsrk() {
        // Radial velocity in astropy's LSRK frame of a source at rest
        // relative to the barycentre, at b = 0. With the apex taken as J2000
        // instead of B1900 these were up to 143 m/s off.
        for (l, expected_mps) in [
            (0.0_f64, 10270.59),
            (30.0, 16553.29),
            (60.0, 18400.55),
            (90.0, 15317.40),
            (150.0, -1235.89),
            (210.0, -16553.29),
        ] {
            let (ra, dec) = equatorial_from_galactic(l.to_radians(), 0.0);
            assert_similar!(1e3 * solar_motion_towards(ra, dec), expected_mps, 0.1);
        }
    }

    #[test]
    fn test_vlsrcorr_from_galactic() {
        // Test that we get the correct VLSR-correction for
        // a given Galactic coordinate and time
        let jdref = Utc.with_ymd_and_hms(2023, 4, 4, 15, 0, 0).unwrap();
        let glon = 140.0_f64.to_radians();
        let vlsrcorr = vlsrcorr_from_galactic(glon, 0.0, jdref);
        // Expected VLSR correction in m/s (was -15443.4 before the target
        // was precessed to the Sun's equinox of date, and -15531.9 before
        // the solar apex was precessed from B1900)
        let expected_vlsrcorr = -15425.152654260395;
        assert_similar!(vlsrcorr, expected_vlsrcorr, 1e-6);
    }

    #[test]
    fn test_vlsrcorr_target_between_6h_and_18h() {
        // l = 210° lies at R.A. ≈ 6.8h. On 2026-10-26 the Earth moves
        // towards it at ~26 km/s, and the solar motion adds ~-16.5 km/s,
        // so the correction is ≈ +9.8 km/s (independent calculation).
        // Before the atan2 fix this returned ≈ -42.7 km/s.
        let when = Utc.with_ymd_and_hms(2026, 10, 26, 7, 38, 6).unwrap();
        let vlsrcorr = vlsrcorr_from_galactic(210.0_f64.to_radians(), 0.0, when);
        assert_similar!(vlsrcorr, 9800.0, 300.0);
    }

    #[test]
    fn refraction_matches_tables_and_mirrors_at_the_zenith() {
        let at = |el: f64| refraction(el.to_radians()).to_degrees();
        // Arcminutes for true elevations at 1010 hPa and 10 °C.
        assert_similar!(at(10.0) * 60.0, 5.4, 0.1);
        assert_similar!(at(45.0) * 60.0, 1.0, 0.05);
        assert_similar!(at(90.0), 0.0, 1e-4);
        assert_similar!(at(170.0), -at(10.0), 1e-9);
    }

    #[test]
    fn test_horizontal_from_sat_eci() {
        //fn horizontal_from_sat_eci(xs: f64, ys: f64, zs: f64, lat: f64, lon: f64, el: f64, when: DateTime<Utc>) -> (f64, f64) {
        // Test that we get the correct horizontal position for a satellite
        // with given ECI position at given time and location
        let jdref = Utc.with_ymd_and_hms(2023, 4, 5, 14, 0, 0).unwrap();
        let lon: f64 = 0.20802143022; // Obs lon
        let lat: f64 = 1.00170457462; // Obs lat
        let el: f64 = 0.0; // Obs el in km
        let eci = (-22923.01754858807, 6273.375502631187, 17649.65857168936);
        // Independent calculation on the WGS84 ellipsoid. On a sphere this was
        // (54.38515, 8.82387).
        let expected_hor = (54.35239, 8.85102);
        let hor = horizontal_from_sat_eci(eci.0, eci.1, eci.2, lat, lon, el, jdref);
        assert_similar!(hor.0.to_degrees(), expected_hor.0, 1e-4);
        assert_similar!(hor.1.to_degrees(), expected_hor.1, 1e-4);
    }
}
