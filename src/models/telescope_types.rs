use crate::coords::{Direction, Location};
use chrono::{DateTime, offset::Utc};
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};
use std::time::Duration;

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub enum TelescopeTarget {
    Equatorial {
        right_ascension: f64, // in radians
        declination: f64,     // in radians
    },
    Galactic {
        longitude: f64, // in radians
        latitude: f64,  // in radians
    },
    Horizontal {
        azimuth: f64,   // in radians
        elevation: f64, // in radians
    },
    Sun,
    Satellite {
        norad_id: u64,
    },
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub enum TelescopeStatus {
    Idle,
    Slewing,
    Tracking,
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
pub struct ObservedSpectra {
    pub frequencies: Vec<f64>,
    pub spectra: Vec<f64>,
    /// Sample time actually integrated into this spectrum: the number of
    /// completed measurement cycles times the per-cycle integration time.
    /// Deliberately *not* the wall-clock span, which also counts per-cycle
    /// retune, stream setup and FFT overhead — the noise in the spectrum
    /// falls with the samples integrated, so that is the number an observer
    /// can reason about. Use `start` and `Utc::now()` for elapsed time.
    pub observation_time: Duration,
    /// When the first measurement cycle began. Recorded separately because
    /// `observation_time` no longer spans wall clock, so it cannot be
    /// subtracted from "now" to recover the start.
    pub start: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
pub struct TelescopeInfo {
    pub id: String,
    pub status: TelescopeStatus,
    pub commanded_horizontal: Option<Direction>,
    pub current_horizontal: Option<Direction>,
    pub current_target: Option<TelescopeTarget>,
    pub most_recent_error: Option<TelescopeError>,
    pub measurement_in_progress: bool,
    pub latest_observation: Option<ObservedSpectra>,
    pub stow_position: Option<Direction>,
    pub service_position: Option<Direction>,
    pub az_offset_rad: f64,
    pub el_offset_rad: f64,
    pub location: Location,
    pub min_elevation_rad: f64,
    pub max_elevation_rad: f64,
    pub webcam_crop: Option<[f64; 4]>, // [x, y, w, h] as fractions of image, top-left origin
    pub receiver_connected: Option<bool>,
    pub controller_connected: Option<bool>,
    pub wind_warning_ms: Option<f64>, // warn if 10-min avg wind exceeds this (m/s)
    pub default_ref_freq_mhz: f64,
    pub default_gain_db: f64,
    /// What the receiver is actually set to, as opposed to the `default_*`
    /// fields above which are only the configured starting points. Recorded
    /// with each observation so an archived spectrum carries the gain, mode
    /// and filter state it was taken with.
    pub receiver_configuration: ReceiverConfiguration,
    /// The system temperature frequency-switched spectra are scaled by to
    /// give antenna temperature, recorded with each observation so a later
    /// change of the configured value does not change what old files claim.
    /// `None` for telescopes that do not scale (the fake one).
    pub tsys_k: Option<f64>,
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
pub enum TelescopeType {
    Salsa,
    Fake,
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
pub struct TelescopeDefinition {
    pub name: String,
    pub location: [f64; 2], // [longitude, latitude] in degrees
    pub min_elevation: f64, // in degrees
    #[serde(default = "default_max_elevation")]
    pub max_elevation: f64, // in degrees
    #[serde(default)]
    pub webcam_crop: Option<[f64; 4]>, // [x, y, w, h] fractions of image, top-left origin
    pub stow_position: Option<[f64; 2]>, // [azimuth, elevation] in degrees
    pub service_position: Option<[f64; 2]>, // [azimuth, elevation] in degrees
    pub telescope_type: TelescopeType,
    pub controller_address: Option<String>,
    pub receiver_address: Option<String>,
    #[serde(default = "default_ref_freq_mhz")]
    pub default_ref_freq_mhz: f64, // default reference frequency in MHz (for freq-switched mode)
    #[serde(default = "default_gain_db")]
    pub default_gain_db: f64, // default receiver gain in dB
    #[serde(default = "default_tsys_k")]
    pub tsys_k: f64, // system temperature in K; scales switched-mode spectra to antenna temperature (Ta)
    #[serde(default)]
    pub wind_warning_ms: Option<f64>, // warn if 10-min avg wind exceeds this (m/s); omit to disable
    #[serde(default)]
    pub gpsdo_enabled: bool, // use external GPSDO for clock/PPS sync (USRP N210)
}

#[derive(Deserialize, PartialEq, Debug, Clone)]
pub struct TelescopesConfig {
    #[serde(default)]
    pub telescopes: Vec<TelescopeDefinition>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
pub enum TelescopeError {
    TargetOutOfElevationRange {
        min_deg: f64,
        max_deg: f64,
    },
    TelescopeIOError(String),
    TelescopeNotConnected,
    ReceiverFailed(String),
    TelescopeBusy,
    /// The controller answers, but the reported position has not changed
    /// for this many seconds although the antenna is far from its commanded
    /// position.
    TelescopeNotMoving {
        seconds: u64,
    },
}

/// Outcome of a pointing calibration: the controller's reported position
/// before the adjustment and the corrected position written to it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CalibrationResult {
    pub previous: Direction,
    pub adjusted: Direction,
}

impl Display for TelescopeTarget {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            TelescopeTarget::Equatorial {
                right_ascension,
                declination,
            } => write!(
                f,
                "Equatorial(ra={:.2}°, dec={:.2}°)",
                right_ascension.to_degrees(),
                declination.to_degrees()
            ),
            TelescopeTarget::Galactic {
                longitude,
                latitude,
            } => write!(
                f,
                "Galactic(lon={:.2}°, lat={:.2}°)",
                longitude.to_degrees(),
                latitude.to_degrees()
            ),
            TelescopeTarget::Horizontal { azimuth, elevation } => write!(
                f,
                "Horizontal(az={:.2}°, el={:.2}°)",
                azimuth.to_degrees(),
                elevation.to_degrees()
            ),
            TelescopeTarget::Sun => write!(f, "Sun"),
            TelescopeTarget::Satellite { norad_id } => {
                write!(f, "Satellite(norad_id={norad_id})")
            }
        }
    }
}

impl Display for TelescopeError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            TelescopeError::TargetOutOfElevationRange { min_deg, max_deg } => f.write_str(
                &format!("Failed to set target, target is out of elevation range ({min_deg:.0}–{max_deg:.0}°).")
            ),
            TelescopeError::TelescopeIOError(message) => f.write_str(&format!(
                "Error in communication with telescope: {}",
                message
            )),
            TelescopeError::TelescopeNotConnected => f.write_str("Telescope is not connected."),
            TelescopeError::TelescopeBusy => {
                f.write_str("Telescope is busy tracking a target. Stop it first.")
            }
            TelescopeError::TelescopeNotMoving { seconds } => f.write_str(&format!(
                "Telescope has not moved for {seconds} s although commanded to a new position."
            )),
            TelescopeError::ReceiverFailed(message) => f.write_str(&format!(
                "Receiver failed: {}",
                message
            )),
        }
    }
}

impl From<std::io::Error> for TelescopeError {
    fn from(error: std::io::Error) -> Self {
        TelescopeError::TelescopeIOError(format!("Communication with telescope failed: {}", error))
    }
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub enum ReceiverError {
    IntegrationAlreadyRunning,
}

impl Display for ReceiverError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ReceiverError::IntegrationAlreadyRunning => f.write_str("Integration already running"),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone, Default)]
pub enum ObservationMode {
    #[default]
    FreqSwitched,
    Raw,
    Interferometry,
}

fn default_max_elevation() -> f64 {
    175.0
}

fn default_tsys_k() -> f64 {
    300.0
}

fn default_center_freq_hz() -> f64 {
    1.4204e9
}

fn default_ref_freq_hz() -> f64 {
    1.4179e9
}

fn default_ref_freq_mhz() -> f64 {
    default_ref_freq_hz() / 1e6
}

fn default_bandwidth_hz() -> f64 {
    2.5e6
}

fn default_gain_db() -> f64 {
    60.0
}

fn default_spectral_channels() -> usize {
    512
}

fn default_rfi_filter() -> bool {
    true
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Copy, Clone)]
pub struct ReceiverConfiguration {
    pub integrate: bool,
    #[serde(default)]
    pub mode: ObservationMode,
    #[serde(default = "default_center_freq_hz")]
    pub center_freq_hz: f64,
    #[serde(default = "default_ref_freq_hz")]
    pub ref_freq_hz: f64,
    #[serde(default = "default_bandwidth_hz")]
    pub bandwidth_hz: f64,
    #[serde(default = "default_gain_db")]
    pub gain_db: f64,
    #[serde(default = "default_spectral_channels")]
    pub spectral_channels: usize,
    #[serde(default = "default_rfi_filter")]
    pub rfi_filter: bool,
    /// Fixed-duration mode: stop after accumulating at least this much
    /// integration time. The measurement loop enforces it itself, on a whole
    /// number of cycles, rather than being cancelled from outside partway
    /// through one — cancelling mid-cycle either discards that cycle's data
    /// or (in Raw mode, which cannot abort a block) runs a whole extra cycle
    /// past the target. `None` integrates until stopped.
    #[serde(default)]
    pub max_duration: Option<Duration>,
}

impl Default for ReceiverConfiguration {
    fn default() -> Self {
        ReceiverConfiguration {
            integrate: false,
            mode: ObservationMode::default(),
            center_freq_hz: default_center_freq_hz(),
            ref_freq_hz: default_ref_freq_hz(),
            bandwidth_hz: default_bandwidth_hz(),
            gain_db: default_gain_db(),
            spectral_channels: default_spectral_channels(),
            rfi_filter: default_rfi_filter(),
            max_duration: None,
        }
    }
}

/// Narrowest bandwidth at which the receivers send 8-bit instead of 16-bit
/// samples. All USRPs share one 1 Gbps link to the server: in 16-bit, one
/// 25 MHz stream nearly fills it, and three at 12.5 MHz would not fit. Halving
/// the sample size at these two bandwidths lets every combination of
/// telescopes run at once, except two at 25 MHz alongside a third.
/// Wide-band signals are noise-like, so 8 bits lose almost nothing once the
/// level is set well (see `auto_level` in `salsa_telescope`).
pub const EIGHT_BIT_MIN_BANDWIDTH_HZ: f64 = 12.5e6;

/// Bits per I or Q component the receiver sends at `bandwidth_hz`.
pub fn sample_bits(bandwidth_hz: f64) -> u32 {
    // The tolerance keeps a 12.5 MHz request from missing by float rounding.
    if bandwidth_hz >= EIGHT_BIT_MIN_BANDWIDTH_HZ - 1.0 {
        8
    } else {
        16
    }
}

/// Sample data a receiver streaming at `bandwidth_hz` puts on the shared
/// network link, in Mbit/s: two components per complex sample.
pub fn link_load_mbps(bandwidth_hz: f64) -> f64 {
    bandwidth_hz / 1e6 * 2.0 * sample_bits(bandwidth_hz) as f64
}

/// Fixed block size, in complex samples, for raw IQ streams feeding the
/// correlator. Both telescope backends produce blocks of this size so the
/// correlator can assume matched FFT lengths.
pub const IQ_BLOCK_SIZE: usize = 8192;

/// One block of raw IQ samples from an interferometry stream, tagged with the
/// timestamp of the first sample. `timestamp_secs` is the USRP hardware time
/// (post-PPS sync) for real telescopes, or a synthetic sample-count-derived
/// time for the fake telescope — either way, two telescopes running with a
/// shared PPS produce comparable values.
#[derive(Debug, Clone)]
pub struct IqBlock {
    pub timestamp_secs: f64,
    pub samples: Vec<rustfft::num_complex::Complex<f32>>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug, Clone)]
pub struct Measurement {
    pub amps: Vec<f64>,
    pub freqs: Vec<f64>,
    //glon: f64,
    //glat: f64,
    pub start: DateTime<Utc>,
    pub duration: Duration,
    //stop: Option<DateTime<Utc>>,
    //vlsr_correction: Option<f64>,
    //telname: String,
    //tellat: f64,
    //tellon: f64,
}
