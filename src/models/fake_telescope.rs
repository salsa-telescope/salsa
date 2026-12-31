use crate::coords::{Direction, Location};
use crate::coords::{horizontal_from_equatorial, horizontal_from_galactic, horizontal_from_sun};
use crate::models::pointing_model::PointingCoefficients;
use crate::models::telescope::Telescope;
use crate::models::telescope_types::{
    CalibrationResult, IQ_BLOCK_SIZE, IqBlock, ObservedSpectra, ReceiverConfiguration,
    ReceiverError, TelescopeError, TelescopeInfo, TelescopeStatus, TelescopeTarget,
};
use crate::tle_cache::TleCacheHandle;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rand::RngExt;
use rand_distr::StandardNormal;
use rustfft::num_complex::Complex;
use std::f64::consts::PI;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, trace};

const FAKE_TELESCOPE_PARKING_HORIZONTAL: Direction = Direction {
    azimuth: 0.0,
    elevation: PI / 2.0,
};

pub const FAKE_TELESCOPE_SLEWING_SPEED: f64 = PI / 10.0;
pub const FAKE_TELESCOPE_CHANNELS: usize = 400;
pub const FAKE_TELESCOPE_CHANNEL_WIDTH: f64 = 2e6f64 / FAKE_TELESCOPE_CHANNELS as f64;
pub const FAKE_TELESCOPE_FIRST_CHANNEL: f64 =
    1.420e9f64 - FAKE_TELESCOPE_CHANNEL_WIDTH * FAKE_TELESCOPE_CHANNELS as f64 / 2f64;
pub const FAKE_TELESCOPE_NOISE: f64 = 2f64;
pub const TELESCOPE_UPDATE_INTERVAL: Duration = Duration::from_secs(1);

struct Inner {
    target: Option<TelescopeTarget>,
    az_offset_rad: f64,
    el_offset_rad: f64,
    horizontal: Direction,
    location: Location,
    min_elevation_rad: f64,
    max_elevation_rad: f64,
    webcam_crop: Option<[f64; 4]>,
    default_ref_freq_hz: f64,
    default_gain_db: f64,
    most_recent_error: Option<TelescopeError>,
    receiver_configuration: ReceiverConfiguration,
    current_spectra: Vec<ObservedSpectra>,
    name: String,
    stow_position: Option<Direction>,
    service_position: Option<Direction>,
    alive: bool,
    tle_cache: TleCacheHandle,
    iq_cancellation_token: Option<CancellationToken>,
    spectrum_cancellation_token: Option<CancellationToken>,
}

pub struct FakeTelescope {
    inner: Arc<Mutex<Inner>>,
}

#[allow(clippy::too_many_arguments)]
pub fn create(
    name: String,
    stow_position: Option<Direction>,
    service_position: Option<Direction>,
    location: Location,
    min_elevation_rad: f64,
    max_elevation_rad: f64,
    webcam_crop: Option<[f64; 4]>,
    default_ref_freq_hz: f64,
    default_gain_db: f64,
    tle_cache: TleCacheHandle,
) -> FakeTelescope {
    let inner = Arc::new(Mutex::new(Inner {
        target: None,
        az_offset_rad: 0.0,
        el_offset_rad: 0.0,
        horizontal: FAKE_TELESCOPE_PARKING_HORIZONTAL,
        location,
        min_elevation_rad,
        max_elevation_rad,
        webcam_crop,
        default_ref_freq_hz,
        default_gain_db,
        most_recent_error: None,
        receiver_configuration: ReceiverConfiguration {
            integrate: false,
            ref_freq_hz: default_ref_freq_hz,
            gain_db: default_gain_db,
            ..Default::default()
        },
        current_spectra: vec![],
        name,
        stow_position,
        service_position,
        alive: true,
        tle_cache,
        iq_cancellation_token: None,
        spectrum_cancellation_token: None,
    }));

    let task_inner = inner.clone();
    tokio::spawn(async move {
        loop {
            {
                let mut inner = task_inner.lock().await;
                if let Err(error) = inner.update(TELESCOPE_UPDATE_INTERVAL) {
                    error!("Failed to update telescope: {}", error);
                }
            }
            tokio::time::sleep(TELESCOPE_UPDATE_INTERVAL).await;
        }
    });

    FakeTelescope { inner }
}

#[async_trait]
impl Telescope for FakeTelescope {
    async fn set_target(
        &self,
        target: TelescopeTarget,
        az_offset_rad: f64,
        el_offset_rad: f64,
    ) -> Result<TelescopeTarget, TelescopeError> {
        let mut inner = self.inner.lock().await;

        inner.most_recent_error = None;
        inner.receiver_configuration.integrate = false;
        inner.current_spectra.clear();

        let raw = calculate_target_horizontal(inner.location, Utc::now(), target, &inner.tle_cache)
            .unwrap_or(Direction {
                azimuth: 0.0,
                elevation: -1.0,
            });
        let target_horizontal = apply_offset(raw, az_offset_rad, el_offset_rad);
        if target_horizontal.elevation < inner.min_elevation_rad
            || target_horizontal.elevation > inner.max_elevation_rad
        {
            info!(
                "Refusing to set target for telescope {} to {}. Target is out of elevation range",
                &inner.name, &target
            );
            Err(TelescopeError::TargetOutOfElevationRange {
                min_deg: inner.min_elevation_rad.to_degrees(),
                max_deg: inner.max_elevation_rad.to_degrees(),
            })
        } else {
            info!(
                "Setting target for telescope {} to {} (az={:.2}°, el={:.2}°)",
                &inner.name,
                &target,
                target_horizontal.azimuth.to_degrees(),
                target_horizontal.elevation.to_degrees()
            );
            inner.az_offset_rad = az_offset_rad;
            inner.el_offset_rad = el_offset_rad;
            inner.target = Some(target);
            Ok(target)
        }
    }

    async fn stop(&self) -> Result<(), TelescopeError> {
        let mut inner = self.inner.lock().await;
        info!("Stopping telescope {}", &inner.name);
        inner.target = None;
        Ok(())
    }

    async fn calibrate(
        &self,
        az_offset_rad: f64,
        el_offset_rad: f64,
    ) -> Result<CalibrationResult, TelescopeError> {
        let mut inner = self.inner.lock().await;
        if inner.target.is_some() {
            return Err(TelescopeError::TelescopeBusy);
        }
        let previous = inner.horizontal;
        let adjusted = Direction {
            azimuth: previous.azimuth - az_offset_rad,
            elevation: previous.elevation - el_offset_rad,
        };
        inner.horizontal = adjusted;
        info!(
            "Calibrated fake telescope {}: az/el ({:.2}°, {:.2}°) -> ({:.2}°, {:.2}°)",
            inner.name,
            previous.azimuth.to_degrees(),
            previous.elevation.to_degrees(),
            adjusted.azimuth.to_degrees(),
            adjusted.elevation.to_degrees(),
        );
        Ok(CalibrationResult { previous, adjusted })
    }

    /// The simulated telescope points perfectly, so there is nothing to correct.
    async fn set_pointing_model(&self, _model: Option<PointingCoefficients>) {}

    async fn restart_controller(&self) -> Result<(), TelescopeError> {
        let inner = self.inner.lock().await;
        info!("Restarted fake controller for {}", inner.name);
        Ok(())
    }

    async fn set_receiver_configuration(
        &self,
        receiver_configuration: ReceiverConfiguration,
    ) -> Result<ReceiverConfiguration, ReceiverError> {
        let mut inner = self.inner.lock().await;

        if receiver_configuration.integrate && !inner.receiver_configuration.integrate {
            if inner.iq_cancellation_token.is_some() {
                return Err(ReceiverError::IntegrationAlreadyRunning);
            }
            info!("Starting integration on {}", &inner.name);
            inner.current_spectra.clear();
            // The fake receiver simulates neither frequency nor gain, but it
            // still keeps the whole configuration: `max_duration` governs when
            // the integration ends, and the rest is reported back through
            // `get_info` so it can be recorded with the observation.
            inner.receiver_configuration = receiver_configuration;
            inner.spectrum_cancellation_token = Some(CancellationToken::new());
        } else if !receiver_configuration.integrate && inner.receiver_configuration.integrate {
            info!("Stopping integration on {}", &inner.name);
            inner.receiver_configuration.integrate = false;
            if let Some(token) = inner.spectrum_cancellation_token.take() {
                token.cancel();
            }
        }
        if !receiver_configuration.integrate
            && let Some(token) = inner.iq_cancellation_token.take()
        {
            token.cancel();
        }
        Ok(inner.receiver_configuration)
    }

    async fn stop_integration(&self) -> Option<ObservedSpectra> {
        let mut inner = self.inner.lock().await;
        if !inner.receiver_configuration.integrate {
            return None;
        }
        info!("Stopping integration on {}", &inner.name);
        inner.receiver_configuration.integrate = false;
        if let Some(token) = inner.spectrum_cancellation_token.take() {
            token.cancel();
        }
        average_spectra(&inner.current_spectra)
    }

    async fn clear_measurements(&self) {
        self.inner.lock().await.current_spectra.clear();
    }

    async fn interferometry_capable(&self) -> bool {
        true
    }

    async fn current_integration_token(&self) -> Option<CancellationToken> {
        self.inner.lock().await.spectrum_cancellation_token.clone()
    }

    async fn get_info(&self) -> Result<TelescopeInfo, TelescopeError> {
        let inner = self.inner.lock().await;

        let (status, commanded_horizontal) = if let Some(target) = inner.target {
            let raw =
                calculate_target_horizontal(inner.location, Utc::now(), target, &inner.tle_cache)
                    .unwrap_or(Direction {
                        azimuth: 0.0,
                        elevation: -1.0,
                    });
            let target_horizontal = apply_offset(raw, inner.az_offset_rad, inner.el_offset_rad);
            let horizontal_offset_squared = (target_horizontal.azimuth - inner.horizontal.azimuth)
                .powi(2)
                + (target_horizontal.elevation - inner.horizontal.elevation).powi(2);
            let status = if horizontal_offset_squared > 0.2f64.to_radians().powi(2) {
                TelescopeStatus::Slewing
            } else {
                TelescopeStatus::Tracking
            };
            (status, Some(target_horizontal))
        } else {
            (TelescopeStatus::Idle, None)
        };

        let latest_observation = average_spectra(&inner.current_spectra);
        Ok(TelescopeInfo {
            id: inner.name.clone(),
            status,
            current_horizontal: Some(inner.horizontal),
            commanded_horizontal,
            current_target: inner.target,
            most_recent_error: inner.most_recent_error.clone(),
            measurement_in_progress: inner.receiver_configuration.integrate,
            latest_observation,
            stow_position: inner.stow_position,
            service_position: inner.service_position,
            az_offset_rad: inner.az_offset_rad,
            el_offset_rad: inner.el_offset_rad,
            location: inner.location,
            min_elevation_rad: inner.min_elevation_rad,
            max_elevation_rad: inner.max_elevation_rad,
            webcam_crop: inner.webcam_crop,
            receiver_connected: None,
            controller_connected: None,
            wind_warning_ms: None,
            default_ref_freq_mhz: inner.default_ref_freq_hz / 1e6,
            default_gain_db: inner.default_gain_db,
            receiver_configuration: inner.receiver_configuration,
            tsys_k: None,
        })
    }
    async fn shutdown(&self) {
        let mut inner = self.inner.lock().await;
        inner.alive = false;
        debug!("Shutting down {}", inner.name);
    }

    async fn start_iq_stream(
        &self,
        config: ReceiverConfiguration,
    ) -> Result<tokio::sync::mpsc::Receiver<IqBlock>, ReceiverError> {
        let mut inner = self.inner.lock().await;
        // Match SalsaTelescope: the receiver can only do one thing at a time,
        // so reject if either an IQ stream or a single-dish integration is
        // already active.
        if inner.iq_cancellation_token.is_some() || inner.receiver_configuration.integrate {
            return Err(ReceiverError::IntegrationAlreadyRunning);
        }
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let token = CancellationToken::new();
        inner.iq_cancellation_token = Some(token.clone());
        let block_size = IQ_BLOCK_SIZE;
        let block_duration = Duration::from_secs_f64(block_size as f64 / config.bandwidth_hz);
        let bandwidth_hz = config.bandwidth_hz;
        tokio::spawn(async move {
            // Synthetic monotonic timestamp in seconds; each block is exactly
            // block_size/bandwidth_hz apart, just like a real continuous stream.
            let mut samples_emitted: u64 = 0;
            while !token.is_cancelled() {
                let samples: Vec<Complex<f32>> = {
                    let mut rng = rand::rng();
                    (0..block_size)
                        .map(|_| {
                            Complex::new(
                                rng.sample::<f32, StandardNormal>(StandardNormal),
                                rng.sample::<f32, StandardNormal>(StandardNormal),
                            )
                        })
                        .collect()
                };
                let timestamp_secs = samples_emitted as f64 / bandwidth_hz;
                samples_emitted += block_size as u64;
                if tx
                    .send(IqBlock {
                        timestamp_secs,
                        samples,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::time::sleep(block_duration).await;
            }
        });
        Ok(rx)
    }
}

impl Inner {
    fn update(&mut self, delta_time: Duration) -> Result<(), TelescopeError> {
        assert!(self.alive);

        if let Some(target) = self.target {
            let now = Utc::now();
            let current_horizontal = self.horizontal;
            let Some(raw) =
                calculate_target_horizontal(self.location, now, target, &self.tle_cache)
            else {
                // Satellite not yet in TLE cache — skip update
                return Ok(());
            };
            let target_horizontal = apply_offset(raw, self.az_offset_rad, self.el_offset_rad);

            if target_horizontal.elevation < self.min_elevation_rad
                || target_horizontal.elevation > self.max_elevation_rad
            {
                info!(
                    "Stopping telescope since target {} is out of elevation range.",
                    &target
                );
                self.most_recent_error = Some(TelescopeError::TargetOutOfElevationRange {
                    min_deg: self.min_elevation_rad.to_degrees(),
                    max_deg: self.max_elevation_rad.to_degrees(),
                });
            } else {
                let max_delta_angle = FAKE_TELESCOPE_SLEWING_SPEED * delta_time.as_secs_f64();
                self.horizontal.azimuth += (target_horizontal.azimuth - current_horizontal.azimuth)
                    .clamp(-max_delta_angle, max_delta_angle);
                self.horizontal.elevation += (target_horizontal.elevation
                    - current_horizontal.elevation)
                    .clamp(-max_delta_angle, max_delta_angle);
            }
        }

        if self.receiver_configuration.integrate {
            // Fixed-duration mode: stop accumulating once the request is
            // covered. The real telescope's `measure()` does the same, so a
            // fixed-duration run behaves the same way in development.
            let accumulated: Duration = self
                .current_spectra
                .iter()
                .map(|spectra| spectra.observation_time)
                .sum();
            if self
                .receiver_configuration
                .max_duration
                .is_none_or(|target| accumulated < target)
            {
                trace!("Pushing spectum...");
                self.current_spectra.push(create_fake_spectra(delta_time))
            }
        }

        Ok(())
    }
}

/// Average the per-tick chunks of one integration into a single spectrum,
/// summing their integration times. `None` when nothing has been collected
/// yet. Both `get_info` (live view) and `stop_integration` (what gets saved)
/// report the same aggregate.
fn average_spectra(chunks: &[ObservedSpectra]) -> Option<ObservedSpectra> {
    let first = chunks.first()?;
    let mut result = ObservedSpectra {
        frequencies: first.frequencies.clone(),
        spectra: vec![0f64; FAKE_TELESCOPE_CHANNELS],
        observation_time: Duration::from_secs(0),
        start: first.start,
    };
    for chunk in chunks {
        result.spectra = result
            .spectra
            .into_iter()
            .zip(chunk.spectra.iter())
            .map(|(a, b)| a + b)
            .collect();
        result.observation_time += chunk.observation_time;
    }
    let n = chunks.len() as f64;
    result.spectra = result.spectra.into_iter().map(|v| v / n).collect();
    Some(result)
}

fn create_fake_spectra(integration_time: Duration) -> ObservedSpectra {
    let mut rng = rand::rng();

    let frequencies: Vec<f64> = (0..FAKE_TELESCOPE_CHANNELS)
        .map(|channel| channel as f64 * FAKE_TELESCOPE_CHANNEL_WIDTH + FAKE_TELESCOPE_FIRST_CHANNEL)
        .collect();
    let spectra: Vec<f64> = vec![5f64; FAKE_TELESCOPE_CHANNELS]
        .into_iter()
        .map(|value| {
            value + FAKE_TELESCOPE_NOISE * rng.sample::<f64, StandardNormal>(StandardNormal)
        })
        .collect();

    ObservedSpectra {
        frequencies,
        spectra,
        observation_time: integration_time,
        // The chunk covers the tick that has just elapsed, so it began one
        // tick ago. The first chunk's `start` is what `average_spectra`
        // reports as the start of the whole integration.
        start: Utc::now() - integration_time,
    }
}

fn calculate_target_horizontal(
    location: Location,
    when: DateTime<Utc>,
    target: TelescopeTarget,
    tle_cache: &TleCacheHandle,
) -> Option<Direction> {
    match target {
        TelescopeTarget::Equatorial {
            right_ascension: ra,
            declination: dec,
        } => Some(horizontal_from_equatorial(location, when, ra, dec)),
        TelescopeTarget::Galactic {
            longitude: l,
            latitude: b,
        } => Some(horizontal_from_galactic(location, when, l, b)),
        TelescopeTarget::Horizontal {
            azimuth: az,
            elevation: el,
        } => Some(Direction {
            azimuth: az,
            elevation: el,
        }),
        TelescopeTarget::Sun => Some(horizontal_from_sun(location, when)),
        TelescopeTarget::Satellite { norad_id } => {
            tle_cache.satellite_direction(norad_id, location, when)
        }
    }
}

fn apply_offset(dir: Direction, az_offset_rad: f64, el_offset_rad: f64) -> Direction {
    let full_circle = 2.0 * PI;
    Direction {
        azimuth: ((dir.azimuth + az_offset_rad) % full_circle + full_circle) % full_circle,
        elevation: dir.elevation + el_offset_rad,
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn telescope() -> FakeTelescope {
        create(
            "test".to_string(),
            None,
            None,
            Location {
                longitude: 0.0,
                latitude: 0.0,
            },
            0.0,
            PI,
            None,
            1417.9e6,
            60.0,
            TleCacheHandle::new(),
        )
    }

    fn integrating(max_duration: Option<Duration>) -> ReceiverConfiguration {
        ReceiverConfiguration {
            integrate: true,
            max_duration,
            ..Default::default()
        }
    }

    /// A fixed-duration request must yield exactly the time asked for: no
    /// short block from stopping mid-cycle, and no extra cycle from stopping
    /// late. Time is paused, so the update loop's one-second ticks are free.
    #[tokio::test(start_paused = true)]
    async fn fixed_duration_integration_accumulates_exactly_what_was_asked_for() {
        let telescope = telescope();
        telescope
            .set_receiver_configuration(integrating(Some(Duration::from_secs(2))))
            .await
            .expect("integration should start");

        // Well past the request: the extra ticks must not be accumulated.
        tokio::time::sleep(Duration::from_secs(10)).await;

        let observed = telescope
            .stop_integration()
            .await
            .expect("an integration of two seconds should have been collected");
        assert_eq!(observed.observation_time, Duration::from_secs(2));
    }

    /// Open-ended integrations keep accumulating until stopped.
    #[tokio::test(start_paused = true)]
    async fn open_ended_integration_keeps_accumulating() {
        let telescope = telescope();
        telescope
            .set_receiver_configuration(integrating(None))
            .await
            .expect("integration should start");

        tokio::time::sleep(Duration::from_secs(10)).await;

        let observed = telescope
            .stop_integration()
            .await
            .expect("an integration should have been collected");
        assert!(
            observed.observation_time >= Duration::from_secs(9),
            "expected around ten seconds, got {:?}",
            observed.observation_time
        );
    }
}
