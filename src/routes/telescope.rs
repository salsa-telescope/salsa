use std::sync::Arc;

use crate::app::AppState;
use crate::coords::vlsrcorr_from_galactic;
use crate::horizon::disturbance;
use crate::i18n::Language;
use crate::models::booking::is_authorized_for_telescope;
use crate::models::telescope::Telescope;
use crate::models::telescope_types::TelescopeStatus;
use crate::models::telescope_types::{TelescopeError, TelescopeInfo, TelescopeTarget};
use crate::models::user::User;
use askama::Template;
use axum::Extension;
use axum::extract::ws::Message;
use axum::{
    Router,
    extract::ws::{WebSocket, WebSocketUpgrade},
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{any, get},
};
use chrono::Utc;
use i18n_embed_fl::fl;
use tokio::time::Duration;
use tokio_util::bytes::Bytes;
use tracing::debug;

pub fn routes(state: AppState) -> Router {
    let telescope_routes = Router::new()
        .route("/state", get(get_state))
        .route("/spectrum", any(spectrum_handle_upgrade));
    Router::new()
        .nest("/{telescope_id}", telescope_routes)
        .with_state(state)
}

async fn spectrum_handle_upgrade(
    upgrade: WebSocketUpgrade,
    Path(telescope_id): Path<String>,
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection, &user, &telescope_id).await? {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    // WebSockets come in as a regular HTTP request, that connection is then
    // upgraded to a socket.
    debug!("Setting up measurement websocket for {}", telescope_id);
    Ok(upgrade.on_upgrade(move |socket| spectrum_handle_websocket(socket, telescope)))
}

/// JSON metadata for the spectrum on screen. The VLSR correction drifts with
/// the Earth's motion, so it is taken at the start of the integration, as
/// `save_observation` does: the live chart and the archive then agree. Before
/// the first integration there is no start, and now is the best available.
fn spectrum_metadata(info: &TelescopeInfo) -> String {
    let when = info
        .latest_observation
        .as_ref()
        .map_or_else(Utc::now, |observation| observation.start);
    let vlsr_correction_mps = match info.current_target {
        Some(TelescopeTarget::Galactic {
            longitude,
            latitude,
        }) => Some(vlsrcorr_from_galactic(longitude, latitude, when)),
        _ => None,
    };
    serde_json::json!({ "vlsr_correction_mps": vlsr_correction_mps }).to_string()
}

async fn spectrum_handle_websocket(mut socket: WebSocket, telescope: Arc<dyn Telescope>) {
    // Start of the integration the client last got metadata for.
    let mut described_start = None;
    if let Ok(info) = telescope.get_info().await {
        described_start = info.latest_observation.as_ref().map(|o| o.start);
        let metadata = spectrum_metadata(&info);
        if socket.send(Message::Text(metadata.into())).await.is_err() {
            return;
        }
    }

    loop {
        let info = telescope.get_info().await;
        // Somehow signal the error ...
        if let Ok(info) = info
            && let Some(observation) = &info.latest_observation
        {
            // A new integration has its own start, and possibly a new target.
            // Keyed on the start alone: retargeting after a stop must not
            // relabel the finished spectrum.
            if described_start != Some(observation.start) {
                described_start = Some(observation.start);
                let metadata = spectrum_metadata(&info);
                if socket.send(Message::Text(metadata.into())).await.is_err() {
                    return;
                }
            }
            // Needed this temporary vector to convince Bytes::from that it
            // could convert. The underlying buffer is maybe just moved?
            //
            // The data is interleaved (freq, spectrum) into one big array
            // and then sent over the socket.
            let byte_vec: Vec<u8> = observation
                .frequencies
                .iter()
                .zip(observation.spectra.iter())
                .flat_map(|(f, v)| {
                    // Pack frequency and amplitude into 16-byte array.
                    // This is one value sent over the socket.
                    let mut res = [0; 16];
                    res[..8].copy_from_slice(&f.to_le_bytes());
                    res[8..].copy_from_slice(&v.to_le_bytes());
                    res
                })
                .collect();
            match socket.send(Message::Binary(Bytes::from(byte_vec))).await {
                Ok(_) => (),
                // No-one is listening anymore.
                Err(_) => return,
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[derive(Debug)]
pub struct TelescopeNotFound;

impl IntoResponse for TelescopeNotFound {
    fn into_response(self) -> Response {
        (StatusCode::NOT_FOUND, "Telescope not found".to_string()).into_response()
    }
}

pub async fn get_state(
    Extension(lang): Extension<Language>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
) -> Result<impl IntoResponse, TelescopeNotFound> {
    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(TelescopeNotFound)?;
    let repeat = crate::routes::observe::active_repeat_series(&state, &telescope_id).await;
    Ok(Html(
        telescope_state(&telescope_id, telescope.as_ref(), lang, repeat.as_ref()).await,
    ))
}

#[derive(Template)]
#[template(path = "telescope_state.html")]
struct TelescopeStateTemplate {
    lang: Language,
    info: TelescopeInfo,
    /// Machine-readable status ("Idle"/"Slewing"/"Tracking"), emitted as a
    /// data attribute for the observe-page JS; the visible text is
    /// translated separately.
    status: String,
    error: String,
    /// Machine-readable error category for the observe-page JS ("" when
    /// there is no error).
    error_kind: &'static str,
    /// An obstacle close to where the telescope points, or low elevation.
    horizon_warning: Option<String>,
    /// True while a repeat series is running on this telescope, whether or
    /// not an integration is in progress right now. The observe page keeps
    /// its controls locked and the End button visible on this rather than on
    /// `info.measurement_in_progress`, which goes false between cycles.
    repeating: bool,
    /// Seconds until the next integration in the series, or `None` while one
    /// is running.
    repeat_next_secs: Option<u64>,
}

#[derive(Template)]
#[template(path = "telescope_state_offline.html")]
struct TelescopeOfflineTemplate {
    lang: Language,
    id: String,
    /// Receiver state, carried through even though the controller is
    /// unreachable: the USRP is a separate device and keeps integrating
    /// whether or not the rotator controller answers. The observe page
    /// derives the Begin/Stop pair from these, so reporting zeros here
    /// would let a second integration be started on top of a running one.
    measuring: bool,
    obs_secs: u64,
}

impl TelescopeOfflineTemplate {
    /// The controller failed but `get_info()` still returned, so the receiver
    /// fields are known and can be reported truthfully.
    fn with_receiver_state(lang: Language, telescope_id: &str, info: &TelescopeInfo) -> Self {
        TelescopeOfflineTemplate {
            lang,
            id: telescope_id.to_string(),
            measuring: info.measurement_in_progress,
            obs_secs: info
                .latest_observation
                .as_ref()
                .map_or(0, |obs| obs.observation_time.as_secs()),
        }
    }

    /// `get_info()` itself failed, so nothing is known about the receiver.
    fn unknown_receiver_state(lang: Language, telescope_id: &str) -> Self {
        TelescopeOfflineTemplate {
            lang,
            id: telescope_id.to_string(),
            measuring: false,
            obs_secs: 0,
        }
    }
}

/// Short, translated description of a telescope error for display to
/// users. The raw `Display` text can carry long transport-level detail
/// (e.g. a full reqwest source chain), which is meant for admins only.
pub fn translate_error(lang: &Language, err: &TelescopeError) -> String {
    match err {
        TelescopeError::TargetOutOfElevationRange { min_deg, max_deg } => {
            fl!(
                lang.loader(),
                "state-error-elevation-range",
                min = format!("{min_deg:.0}"),
                max = format!("{max_deg:.0}")
            )
        }
        TelescopeError::TelescopeIOError(_) => fl!(lang.loader(), "state-error-io"),
        TelescopeError::TelescopeNotConnected => {
            fl!(lang.loader(), "state-error-not-connected")
        }
        TelescopeError::TelescopeNotMoving { seconds } => {
            fl!(
                lang.loader(),
                "state-error-not-moving",
                seconds = seconds.to_string()
            )
        }
        TelescopeError::ReceiverFailed(msg) => {
            fl!(lang.loader(), "state-error-receiver", msg = msg.as_str())
        }
        // Calibration rejections are reported synchronously to the
        // admin page and never stored in most_recent_error.
        TelescopeError::TelescopeBusy => err.to_string(),
    }
}

pub async fn telescope_state(
    telescope_id: &str,
    telescope: &dyn Telescope,
    lang: Language,
    repeat: Option<&crate::app::RepeatSeries>,
) -> String {
    match telescope.get_info().await {
        Ok(info)
            if matches!(
                info.most_recent_error,
                Some(TelescopeError::TelescopeIOError(_) | TelescopeError::TelescopeNotConnected)
            ) =>
        {
            TelescopeOfflineTemplate::with_receiver_state(lang, telescope_id, &info)
                .render()
                .expect("Template rendering should always succeed")
        }
        Ok(info) => TelescopeStateTemplate {
            lang,
            info: info.clone(),
            repeating: repeat.is_some(),
            repeat_next_secs: repeat.and_then(|r| r.seconds_until_next()),
            // Elevation-range checks only reject targets below the
            // telescope's hard minimum; a commanded position can still sit
            // low enough, or close enough to an obstacle, that the
            // spectrum is degraded. Only warn
            // while the telescope is actually going to / on a target; an
            // idle telescope's commanded position is meaningless.
            horizon_warning: match &info.status {
                TelescopeStatus::Idle => None,
                TelescopeStatus::Slewing | TelescopeStatus::Tracking => info
                    .commanded_horizontal
                    .and_then(|dir| Some(disturbance(telescope_id, dir)?.warning(lang, dir))),
            },
            status: match &info.status {
                TelescopeStatus::Idle => "Idle".to_string(),
                TelescopeStatus::Slewing => "Slewing".to_string(),
                TelescopeStatus::Tracking => "Tracking".to_string(),
            },
            error: info
                .most_recent_error
                .as_ref()
                .map(|err| translate_error(&lang, err))
                .unwrap_or_default(),
            error_kind: match &info.most_recent_error {
                Some(TelescopeError::TargetOutOfElevationRange { .. }) => "elevation",
                Some(TelescopeError::TelescopeIOError(_)) => "io",
                Some(TelescopeError::TelescopeNotConnected) => "not-connected",
                Some(TelescopeError::ReceiverFailed(_)) => "receiver",
                Some(TelescopeError::TelescopeBusy) => "busy",
                Some(TelescopeError::TelescopeNotMoving { .. }) => "not-moving",
                None => "",
            },
        }
        .render()
        .expect("Template rendering should always succeed"),
        Err(_) => TelescopeOfflineTemplate::unknown_receiver_state(lang, telescope_id)
            .render()
            .expect("Template rendering should always succeed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coords::Direction;
    use crate::models::mock_telescope::{MockTelescope, mock_info, observed_for};

    /// A telescope reporting a controller error alongside a live receiver — a
    /// state the fake telescope cannot reach, since it never raises
    /// `TelescopeIOError`.
    fn info_with(
        most_recent_error: Option<TelescopeError>,
        measurement_in_progress: bool,
        observation_time: Duration,
    ) -> TelescopeInfo {
        TelescopeInfo {
            most_recent_error,
            measurement_in_progress,
            latest_observation: Some(observed_for(observation_time)),
            ..mock_info()
        }
    }

    /// The live chart must use the same VLSR correction as the archive, which
    /// takes it at the start of the integration, however late the page connects.
    #[test]
    fn spectrum_metadata_uses_the_start_of_the_integration() {
        let start = Utc::now() - chrono::Duration::days(30);
        let (longitude, latitude) = (140.0_f64.to_radians(), 0.0);
        let mut observation = observed_for(Duration::from_secs(10));
        observation.start = start;
        let info = TelescopeInfo {
            current_target: Some(TelescopeTarget::Galactic {
                longitude,
                latitude,
            }),
            latest_observation: Some(observation),
            ..mock_info()
        };

        let metadata: serde_json::Value = serde_json::from_str(&spectrum_metadata(&info)).unwrap();
        let sent = metadata["vlsr_correction_mps"].as_f64().unwrap();

        let archived = vlsrcorr_from_galactic(longitude, latitude, start);
        assert!((sent - archived).abs() < 1e-6, "{sent} != {archived}");
    }

    /// The rotator controller and the receiver are separate devices, so an
    /// unreachable controller must not make the page report the receiver as
    /// idle: the observe page would then leave Begin clickable and let a
    /// second integration start on top of the running one.
    #[tokio::test]
    async fn controller_offline_still_reports_the_receiver_as_measuring() {
        for error in [
            TelescopeError::TelescopeIOError("connection reset".to_string()),
            TelescopeError::TelescopeNotConnected,
        ] {
            let telescope =
                MockTelescope::returning(Ok(info_with(Some(error), true, Duration::from_secs(42))));
            let rendered =
                telescope_state("vale", telescope.as_ref(), Language::default(), None).await;

            assert!(
                rendered.contains(r#"data-measuring="true""#),
                "offline partial should report the live receiver as measuring, got: {rendered}"
            );
            assert!(
                rendered.contains(r#"data-obs-secs="42""#),
                "offline partial should carry the real integration time, got: {rendered}"
            );
            // The controller-offline banner is unaffected by the fix.
            assert!(
                rendered.contains(r#"data-status="Offline""#),
                "offline partial should still report the controller as offline, got: {rendered}"
            );
        }
    }

    /// State errors use the same danger callout as the page's other errors,
    /// and keep the data-error-kind the observe-page script reads.
    #[tokio::test]
    async fn stall_error_is_shown_as_a_danger_callout() {
        let telescope = MockTelescope::returning(Ok(info_with(
            Some(TelescopeError::TelescopeNotMoving { seconds: 10 }),
            false,
            Duration::from_secs(0),
        )));
        let rendered = telescope_state("vale", telescope.as_ref(), Language::default(), None).await;
        assert!(
            rendered.contains(
                r#"<div class="callout bg-danger-bg border-danger-border font-semibold text-danger" data-error-kind="not-moving">"#
            ),
            "stall error should render as a danger callout, got: {rendered}"
        );
        assert!(
            rendered.contains("has not moved for 10 s"),
            "got: {rendered}"
        );
    }

    /// The warning follows the recommended limit and links to the page that
    /// shows what is in the way.
    #[tokio::test]
    async fn horizon_warnings_link_to_the_horizon_page() {
        for (azimuth, elevation, warning) in [
            (120.0_f64, 14.9_f64, Some("only 14.9° above")),
            (120.0, 15.1, None),
            (167.0, 20.0, Some("close to the twin telescope OTTS")),
            (167.0, 30.0, None),
        ] {
            let telescope = MockTelescope::returning(Ok(TelescopeInfo {
                status: TelescopeStatus::Tracking,
                commanded_horizontal: Some(Direction {
                    azimuth: azimuth.to_radians(),
                    elevation: elevation.to_radians(),
                }),
                ..mock_info()
            }));
            let rendered =
                telescope_state("vale", telescope.as_ref(), Language::default(), None).await;
            assert_eq!(
                rendered.contains(r#"href="/technical/horizon""#),
                warning.is_some(),
                "{azimuth}/{elevation}: {rendered}"
            );
            assert!(
                warning.is_none_or(|text| rendered.contains(text)),
                "{azimuth}/{elevation}: {rendered}"
            );
        }
    }

    #[tokio::test]
    async fn controller_offline_reports_an_idle_receiver_as_idle() {
        let telescope = MockTelescope::returning(Ok(info_with(
            Some(TelescopeError::TelescopeNotConnected),
            false,
            Duration::from_secs(0),
        )));
        let rendered = telescope_state("vale", telescope.as_ref(), Language::default(), None).await;

        assert!(rendered.contains(r#"data-measuring="false""#));
        assert!(rendered.contains(r#"data-obs-secs="0""#));
    }

    /// While data is being integrated the header says Observing, but
    /// data-status stays Tracking: the observe-page JS keys off it.
    #[tokio::test]
    async fn tracking_while_measuring_reads_observing() {
        let measuring = MockTelescope::returning(Ok(info_with(None, true, Duration::from_secs(5))));
        let rendered = telescope_state("vale", measuring.as_ref(), Language::default(), None).await;
        assert!(
            rendered.contains(r#"data-status="Tracking""#),
            "got: {rendered}"
        );
        assert!(rendered.contains("Observing"), "got: {rendered}");

        let idle = MockTelescope::returning(Ok(info_with(None, false, Duration::from_secs(0))));
        let rendered = telescope_state("vale", idle.as_ref(), Language::default(), None).await;
        assert!(
            rendered.contains(r#"data-status="Tracking""#),
            "got: {rendered}"
        );
        assert!(!rendered.contains("Observing"), "got: {rendered}");

        // Between cycles of a repeat series nothing is integrating, but the
        // series is still running.
        let series = crate::app::RepeatSeries {
            token: tokio_util::sync::CancellationToken::new(),
            next_start_unix_ms: std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0)),
        };
        let rendered =
            telescope_state("vale", idle.as_ref(), Language::default(), Some(&series)).await;
        assert!(rendered.contains("Observing"), "got: {rendered}");
    }

    /// `get_info()` itself failed, so there is no receiver state to report.
    /// Idle is the safe assumption: it keeps Begin available rather than
    /// stranding the page on a Stop button for an integration we cannot see.
    #[tokio::test]
    async fn unreachable_telescope_reports_an_unknown_receiver_as_idle() {
        let telescope = MockTelescope::returning(Err(TelescopeError::TelescopeNotConnected));
        let rendered = telescope_state("vale", telescope.as_ref(), Language::default(), None).await;

        assert!(rendered.contains(r#"data-measuring="false""#));
        assert!(rendered.contains(r#"data-obs-secs="0""#));
    }
}
