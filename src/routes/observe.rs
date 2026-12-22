use crate::app::{AppState, RepeatSeries};
use crate::coords::{
    Direction, Location, horizontal_from_equatorial, horizontal_from_galactic, horizontal_from_sun,
    vlsrcorr_from_galactic,
};
use crate::geoip::lookup_country;
use crate::i18n::Language;
use crate::middleware::session::{clear_session_cookie, session_cookie};
use crate::models::booking::{consecutive_booking_end, is_authorized_for_telescope};
use crate::models::guest::{EndReason, GuestSession, StartError, touch_if_guest};
use crate::models::maintenance::fetch_maintenance_set;
use crate::models::observation::Observation;
use crate::models::telescope::{Telescope, sort_by_preference};
use crate::models::telescope_types::{
    ObservationMode, ObservedSpectra, ReceiverConfiguration, ReceiverError, TelescopeError,
    TelescopeInfo, TelescopeStatus, TelescopeTarget, link_load_mbps,
};
use crate::models::user::User;
use crate::routes::index::render_main;
use crate::routes::telescope::telescope_state;
use crate::tle_cache::TleCacheHandle;
use i18n_embed_fl::fl;

use askama::Template;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header::SET_COOKIE};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use axum::{
    Router,
    routing::{get, post},
};
use chrono::Utc;
use rusqlite::Connection;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

pub fn routes(state: AppState) -> Router {
    let observe_routes = Router::new()
        .route("/", get(get_observe))
        .route("/not-available", get(get_observe_not_available))
        .route("/maintenance", get(get_observe_maintenance))
        .route("/preview", get(get_preview))
        .route("/booking-end-time", get(get_booking_end_time))
        .route("/set-target", post(set_target))
        .route("/stop-telescope", post(stop_telescope))
        .route("/observe", post(start_observe))
        .route("/stop", post(stop_observe))
        .route("/satellites", get(get_satellites));
    Router::new()
        .route("/", get(get_observe_landing))
        .route("/guest/start", post(start_guest_session_auto))
        .route("/guest/start/{telescope_id}", post(start_guest_session))
        .route("/guest/end", post(end_guest_session))
        .route("/guest/status", get(get_guest_status))
        .nest("/{telescope_id}", observe_routes)
        .with_state(state)
}

/// Fetch the user's active guest session, if any. Returns `None` for
/// non-guest users (cheap short-circuit) and silently swallows query
/// errors — the banner is best-effort UI.
async fn maybe_guest_session_for(state: &AppState, user: &User) -> Option<GuestSession> {
    if user.provider != "guest" {
        return None;
    }
    GuestSession::fetch_active_for_user(state.database_connection.clone(), user.id)
        .await
        .ok()
        .flatten()
}

#[derive(Template)]
#[template(path = "observe_landing.html")]
struct ObserveLandingTemplate {
    lang: Language,
    active_bookings: Vec<String>,
    interferometry_available: bool,
}

async fn get_observe_landing(
    Extension(lang): Extension<Language>,
    State(state): State<AppState>,
    Extension(user): Extension<Option<User>>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/auth/login").into_response();
    };
    // Guests don't book — the landing page would be empty for them. Send
    // them straight to their active session's telescope page so the
    // "Observe" nav link is a way back into the session, not a dead end.
    if user.provider == "guest" {
        if let Some(gs) = maybe_guest_session_for(&state, &user).await {
            return Redirect::to(&format!("/observe/{}", gs.telescope_id)).into_response();
        }
        // Cookie still alive but session ended (idle/preempted/etc.) —
        // nothing useful to show; bounce home.
        return Redirect::to("/").into_response();
    }
    let now = chrono::Utc::now();
    let active_bookings =
        crate::models::booking::Booking::fetch_for_user(state.database_connection.clone(), &user)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|b| b.active_at(&now))
            .map(|b| b.telescope_name)
            .collect::<Vec<_>>();
    let interferometry_available = if active_bookings.len() >= 2 && user.is_admin {
        let mut all_capable = true;
        for name in &active_bookings {
            match state.telescopes.get(name).await {
                Some(tel) if tel.interferometry_capable().await => {}
                _ => {
                    all_capable = false;
                    break;
                }
            }
        }
        all_capable
    } else {
        false
    };
    let content = ObserveLandingTemplate {
        lang,
        active_bookings,
        interferometry_available,
    }
    .render()
    .expect("Template should always succeed");
    Html(render_main(Some(user), lang, content)).into_response()
}

#[derive(Deserialize)]
struct PreviewQuery {
    coordinate_system: Option<String>,
    x: Option<String>,
    y: Option<String>,
    #[serde(default)]
    az_offset_deg: f64,
    #[serde(default)]
    el_offset_deg: f64,
}

async fn get_booking_end_time(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
) -> impl IntoResponse {
    let Some(user) = user else {
        return String::new();
    };
    consecutive_booking_end(state.database_connection, &user, &telescope_id)
        .await
        .ok()
        .flatten()
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

async fn get_preview(
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
    Query(query): Query<PreviewQuery>,
) -> impl IntoResponse {
    let telescope_info = match state.telescopes.get(&telescope_id).await {
        Some(telescope) => telescope.get_info().await.ok(),
        None => None,
    };
    let location = telescope_info
        .as_ref()
        .map(|i| i.location)
        .unwrap_or(Location {
            longitude: 0.0,
            latitude: 0.0,
        });

    let x = query.x.as_deref().and_then(parse_degrees);
    let y = query.y.as_deref().and_then(parse_degrees);

    let az_offset_rad = query.az_offset_deg.to_radians();
    let el_offset_rad = query.el_offset_deg.to_radians();

    // Stow and Service are fixed mechanical positions, not sky targets: shown
    // and commanded exactly as configured, with no az/el offsets applied.
    let is_fixed_position = matches!(
        query.coordinate_system.as_deref(),
        Some("stow") | Some("service")
    );

    let calculated = if query.coordinate_system.as_deref() == Some("stow") {
        telescope_info.and_then(|i| i.stow_position)
    } else if query.coordinate_system.as_deref() == Some("service") {
        telescope_info.and_then(|i| i.service_position)
    } else if query.coordinate_system.as_deref() == Some("sun") {
        Some(horizontal_from_sun(location, Utc::now()))
    } else if query.coordinate_system.as_deref() == Some("gnss") {
        query
            .x
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|norad_id| {
                state
                    .tle_cache
                    .satellite_direction(norad_id, location, Utc::now())
            })
    } else {
        match (&query.coordinate_system, x, y) {
            (Some(cs), Some(x), Some(y)) => {
                let x_rad = x.to_radians();
                let y_rad = y.to_radians();
                match cs.as_str() {
                    "galactic" => {
                        Some(horizontal_from_galactic(location, Utc::now(), x_rad, y_rad))
                    }
                    "equatorial" => Some(horizontal_from_equatorial(
                        location,
                        Utc::now(),
                        x_rad,
                        y_rad,
                    )),
                    "horizontal" => Some(Direction {
                        azimuth: x_rad,
                        elevation: y_rad,
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    };

    let calculated = if is_fixed_position {
        calculated
    } else {
        calculated.map(|dir| {
            let full_circle = 2.0 * std::f64::consts::PI;
            Direction {
                azimuth: ((dir.azimuth + az_offset_rad) % full_circle + full_circle) % full_circle,
                elevation: dir.elevation + el_offset_rad,
            }
        })
    };

    let current = match state.telescopes.get(&telescope_id).await {
        Some(telescope) => telescope
            .get_info()
            .await
            .ok()
            .and_then(|i| i.current_horizontal),
        None => None,
    };

    let fmt = |d: Option<Direction>, decimals: usize| match d {
        Some(dir) => (
            format!("{:.prec$}", dir.azimuth.to_degrees(), prec = decimals),
            format!("{:.prec$}", dir.elevation.to_degrees(), prec = decimals),
        ),
        None => ("&mdash;".to_string(), "&mdash;".to_string()),
    };

    let (calc_az, calc_el) = fmt(calculated, 3);
    let (cur_az, cur_el) = fmt(current, 1);

    Html(format!(
        r#"<span class="text-gray-400">Calc.</span>
<span class="text-gray-400">Az</span>
<span class="font-mono">{calc_az}&deg;</span>
<span class="text-gray-400">El</span>
<span class="font-mono">{calc_el}&deg;</span>
<span class="text-gray-400">Current</span>
<span class="text-gray-400">Az</span>
<span class="font-mono">{cur_az}&deg;</span>
<span class="text-gray-400">El</span>
<span class="font-mono">{cur_el}&deg;</span>"#
    ))
}

async fn get_satellites(
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
) -> impl IntoResponse {
    let location = match state.telescopes.get(&telescope_id).await {
        Some(telescope) => telescope
            .get_info()
            .await
            .map(|i| i.location)
            .unwrap_or(Location {
                longitude: 0.0,
                latitude: 0.0,
            }),
        None => Location {
            longitude: 0.0,
            latitude: 0.0,
        },
    };
    axum::Json(state.tle_cache.satellites_json(location, Utc::now()))
}

#[derive(Deserialize, Debug)]
struct Target {
    x: Option<String>, // Degrees; not required when coordinate_system == "sun", "stow", or "service"
    y: Option<String>, // Degrees; not required when coordinate_system == "sun", "stow", or "service"
    coordinate_system: String,
    #[serde(default)]
    az_offset_deg: f64,
    #[serde(default)]
    el_offset_deg: f64,
}

impl IntoResponse for ReceiverError {
    fn into_response(self) -> Response {
        error_response(format!("{self}"))
    }
}

#[derive(Template)]
#[template(path = "error_callout.html")]
struct ErrorCallout {
    message: String,
}

fn error_response(message: String) -> Response {
    // Create a response that will specifically update the error box on the page.
    let body = ErrorCallout { message }
        .render()
        .expect("Rendering error_callout.html should never fail");
    Response::builder()
        .status(StatusCode::OK) // Needs to be ok to be picked up by htmx.
        .header("HX-Retarget", "#errors")
        .header("HX-Reswap", "innerHTML")
        .body(Body::from(body))
        .expect("Building a response should never fail")
}

async fn set_target(
    Extension(lang): Extension<Language>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
    Extension(user): Extension<Option<User>>,
    Form(target): Form<Target>,
) -> Result<Response, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection.clone(), &user, &telescope_id).await?
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    touch_if_guest(state.database_connection.clone(), &user).await;

    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;

    // Close out any integration still open on the *current* target before
    // pointing somewhere else. It has to happen here, ahead of the move: once
    // the tracker takes the new target, `get_info()` reports it, and the
    // spectrum — measured at the old position — would be filed under the new
    // one. A no-op when nothing is running, so it is safe on every move.
    //
    // This is also what leaves the telescope in a clean state for the next
    // `start_observe`: an integration whose measurement loop has finished but
    // whose `active_integration` has not been reaped yet still counts as
    // running, and starting on top of it silently does nothing.
    stop_and_save_detached(
        telescope.clone(),
        state.database_connection.clone(),
        user.clone(),
        state.tle_cache.clone(),
    )
    .await;

    let mut az_offset_rad = target.az_offset_deg.to_radians();
    let mut el_offset_rad = target.el_offset_deg.to_radians();

    // Stow and Service are fixed mechanical positions rather than sky targets:
    // going there means going *exactly* there. The preview already ignores the
    // az/el offsets for them, and applying the offsets here would both
    // contradict it and, since a Service position typically sits right on
    // `min_elevation`, let a stray negative offset push the move out of the
    // allowed elevation range and fail it outright.
    let telescope_target = if matches!(target.coordinate_system.as_str(), "stow" | "service") {
        let info = telescope.get_info().await.map_err(|err| {
            error!("Failed to get telescope info: {err}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        let position = if target.coordinate_system == "stow" {
            info.stow_position
        } else {
            info.service_position
        }
        .ok_or_else(|| {
            error!(
                "No {} position configured for telescope {telescope_id}",
                target.coordinate_system
            );
            StatusCode::NOT_FOUND
        })?;
        az_offset_rad = 0.0;
        el_offset_rad = 0.0;
        TelescopeTarget::Horizontal {
            azimuth: position.azimuth,
            elevation: position.elevation,
        }
    } else if target.coordinate_system == "sun" {
        TelescopeTarget::Sun
    } else if target.coordinate_system == "gnss" {
        let Some(norad_id) = target.x.as_deref().and_then(|s| s.parse::<u64>().ok()) else {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-select-satellite"
            )));
        };
        TelescopeTarget::Satellite { norad_id }
    } else {
        let Some(x_rad) = target
            .x
            .as_deref()
            .and_then(parse_degrees)
            .map(f64::to_radians)
        else {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-invalid-coords"
            )));
        };
        let Some(y_rad) = target
            .y
            .as_deref()
            .and_then(parse_degrees)
            .map(f64::to_radians)
        else {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-invalid-coords"
            )));
        };
        // Galactic latitude and declination are only defined within ±90°.
        // Larger values happen to land on a real sky point, but the saved
        // observation would then carry a coordinate that does not exist.
        if matches!(target.coordinate_system.as_str(), "galactic" | "equatorial")
            && y_rad.abs() > std::f64::consts::FRAC_PI_2
        {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-latitude-range"
            )));
        }
        match target.coordinate_system.as_str() {
            "galactic" => TelescopeTarget::Galactic {
                longitude: x_rad,
                latitude: y_rad,
            },
            "equatorial" => TelescopeTarget::Equatorial {
                right_ascension: x_rad,
                declination: y_rad,
            },
            "horizontal" => TelescopeTarget::Horizontal {
                azimuth: x_rad,
                elevation: y_rad,
            },
            coordinate_system => {
                debug!("Unkown coordinate system {coordinate_system}");
                return Err(StatusCode::BAD_REQUEST);
            }
        }
    };

    match telescope
        .set_target(telescope_target, az_offset_rad, el_offset_rad)
        .await
    {
        Err(TelescopeError::TargetOutOfElevationRange { min_deg, max_deg }) => {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-elevation-range",
                min = format!("{min_deg:.0}"),
                max = format!("{max_deg:.0}")
            )));
        }
        Err(err) => {
            error!("Failed to set target: {err}.");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        Ok(_) => {}
    }
    Ok(error_response(String::new()))
}

/// Stop the in-flight integration on `telescope` and persist the resulting
/// spectrum to the database. Three call sites use this: the End button
/// handler, the booking_monitor at handover, and the fixed-duration auto-stop
/// task started by `start_observe`. Each previously inlined the same
/// `get_info → stop_integration → save_observation` sequence; centralising it
/// keeps the behaviour identical and makes future changes (e.g. adding
/// instrumentation) a one-place edit.
pub(crate) async fn stop_and_save_observation(
    telescope: &dyn Telescope,
    connection: Arc<Mutex<Connection>>,
    user: &User,
    tle_cache: &TleCacheHandle,
) {
    // get_info before stop so the snapshot reflects the integration's target:
    // callers such as `set_target` move the telescope immediately afterwards.
    let info_started = Instant::now();
    let info_before_stop = telescope.get_info().await;
    let info_ms = info_started.elapsed().as_millis();

    let stop_started = Instant::now();
    let stop_result = telescope.stop_integration().await;
    let stop_ms = stop_started.elapsed().as_millis();

    let Some(spectra) = stop_result else {
        // Routine when nothing was running — the reaps in `set_target` and
        // `start_observe` call this unconditionally. `stop_integration` logs
        // the cases where an integration *was* running but yielded nothing.
        return;
    };

    // Past this point the spectrum has been taken out of the telescope and
    // exists only here, so every path has to end in a save or an explicit
    // complaint. Returning quietly would destroy an observation.
    let info = match info_before_stop {
        Ok(info) => info,
        Err(err) => {
            warn!(
                "Could not read telescope info before stopping the integration ({err}); \
                 retrying after the stop rather than discarding the spectrum"
            );
            match telescope.get_info().await {
                Ok(info) => info,
                Err(err) => {
                    error!(
                        "Discarding a completed spectrum: telescope info unreadable ({err}), \
                         so there is no target to file it against"
                    );
                    return;
                }
            }
        }
    };
    let save_started = Instant::now();
    save_observation(connection, user, &info, &spectra, tle_cache).await;
    // One line per real stop — the early return above means this never fires
    // for the routine no-op reaps. `integration exit` is the wait for the
    // measurement loop to notice the cancellation and hand back its spectrum,
    // which it can only do at a cycle boundary; compare the total against the
    // "slow request" line to see what the surrounding page render costs.
    info!(
        "Stop timing on {}: info {info_ms} ms, integration exit {stop_ms} ms, save {} ms",
        info.id,
        save_started.elapsed().as_millis()
    );
}

/// Run [`stop_and_save_observation`] where an abandoned request cannot take
/// the spectrum with it.
///
/// `stop_integration` marks the receiver stopped and lifts the integration out
/// of the telescope *before* it awaits the measurement task, and that await is
/// the best part of a second — 0.8 to 2.2 s on vale. From the moment it
/// begins, the spectrum exists nowhere but in this future. A request that ends
/// early takes the future down with it, so the telescope stops and the
/// observation is simply lost, silently: the code never reaches any of the
/// paths that would complain.
///
/// That happened on torre on 2026-08-13 — "Stopping integration on torre" and
/// then nothing at all, no save and no error. Running the sequence on its own
/// task decouples it from the request; awaiting the handle keeps the response
/// honest for a client that is still listening.
pub(crate) async fn stop_and_save_detached(
    telescope: Arc<dyn Telescope>,
    connection: Arc<Mutex<Connection>>,
    user: User,
    tle_cache: TleCacheHandle,
) {
    let task = tokio::spawn(async move {
        stop_and_save_observation(telescope.as_ref(), connection, &user, &tle_cache).await;
    });
    if let Err(err) = task.await {
        error!("The stop-and-save task did not finish: {err}");
    }
}

pub(crate) async fn save_observation(
    connection: Arc<Mutex<Connection>>,
    user: &User,
    info: &TelescopeInfo,
    spectra: &ObservedSpectra,
    tle_cache: &TleCacheHandle,
) {
    // Guest sessions are explicitly ephemeral — the live spectrum is shown
    // in the chart while observing, but nothing is persisted to the DB.
    if user.provider == "guest" {
        info!(
            "Not saving observation on {}: guest sessions are not persisted",
            info.id
        );
        return;
    }
    let integration_time_secs = spectra.observation_time.as_secs_f64();
    // A spectrum with no completed cycles is not an observation: its
    // amplitudes are still the zeros the measurement was initialised with.
    // This happens when a stop lands on an integration that is still
    // starting up, which the measurement loop now bails out of before
    // pushing anything — but the check is cheap and covers every backend.
    if integration_time_secs <= 0.0 {
        info!(
            "Not saving observation on {}: the integration was stopped before it \
             completed a cycle, so there is no spectrum",
            info.id
        );
        return;
    }
    // Taken from the measurement rather than derived as `now - observation_time`:
    // `observation_time` counts sample time only, so subtracting it from now
    // would place the start of a long run well after it actually began.
    let start_time = spectra.start;

    let Some(current_target) = info.current_target else {
        error!(
            "Discarding a {integration_time_secs} s spectrum from {}: the telescope reports \
             no current target, so there is nothing to file it against",
            info.id
        );
        return;
    };
    let az_offset_deg = info.az_offset_rad.to_degrees();
    let el_offset_deg = info.el_offset_rad.to_degrees();
    let stored_az_offset = if az_offset_deg.abs() > 1e-9 {
        Some(az_offset_deg)
    } else {
        None
    };
    let stored_el_offset = if el_offset_deg.abs() > 1e-9 {
        Some(el_offset_deg)
    } else {
        None
    };
    let location = info.location;
    let (coordinate_system, target_x, target_y, vlsr_correction_mps): (
        String,
        f64,
        f64,
        Option<f64>,
    ) = match current_target {
        TelescopeTarget::Equatorial {
            right_ascension,
            declination,
        } => (
            "equatorial".into(),
            right_ascension.to_degrees(),
            declination.to_degrees(),
            None,
        ),
        TelescopeTarget::Galactic {
            longitude,
            latitude,
        } => (
            "galactic".into(),
            longitude.to_degrees(),
            latitude.to_degrees(),
            Some(vlsrcorr_from_galactic(longitude, latitude, start_time)),
        ),
        TelescopeTarget::Horizontal { azimuth, elevation } => (
            "horizontal".into(),
            azimuth.to_degrees(),
            elevation.to_degrees(),
            None,
        ),
        TelescopeTarget::Sun => {
            let sun = horizontal_from_sun(location, start_time);
            (
                "sun".into(),
                sun.azimuth.to_degrees(),
                sun.elevation.to_degrees(),
                None,
            )
        }
        TelescopeTarget::Satellite { norad_id } => {
            let (az, el) = tle_cache
                .satellite_direction(norad_id, location, start_time)
                .map(|d| (d.azimuth.to_degrees(), d.elevation.to_degrees()))
                .unwrap_or((0.0, 0.0));
            let name = tle_cache
                .satellite_name(norad_id)
                .unwrap_or_else(|| norad_id.to_string());
            (format!("gnss:{name}"), az, el, None)
        }
    };

    let frequencies_json = match serde_json::to_string(&spectra.frequencies) {
        Ok(json) => json,
        Err(err) => {
            error!("Failed to serialize frequencies: {err}");
            return;
        }
    };
    let amplitudes_json = match serde_json::to_string(&spectra.spectra) {
        Ok(json) => json,
        Err(err) => {
            error!("Failed to serialize amplitudes: {err}");
            return;
        }
    };

    if let Err(err) = Observation::create(
        connection,
        user,
        &info.id,
        start_time,
        &coordinate_system,
        target_x,
        target_y,
        integration_time_secs,
        &frequencies_json,
        &amplitudes_json,
        vlsr_correction_mps,
        stored_az_offset,
        stored_el_offset,
        &info.receiver_configuration,
        info.tsys_k,
    )
    .await
    {
        error!("Failed to save observation: {err:?}");
    } else {
        // Logged so a successful save is distinguishable from the paths that
        // drop a spectrum. Without it, "nothing in the archive" and "saved
        // normally" look identical in the journal.
        info!(
            "Saved observation on {}: {integration_time_secs} s, {coordinate_system} \
             ({target_x:.1}, {target_y:.1}), started {start_time}",
            info.id
        );
    }
}

/// The submitted repeat interval was outside the allowed range.
#[derive(Debug)]
enum RepeatIntervalError {
    /// Outside the fixed 5 s .. 1 h bounds.
    OutOfRange,
    /// Shorter than the integration it is meant to repeat, which cannot be
    /// honoured: the next cycle would already be due before the current one
    /// finished.
    ShorterThanIntegration { integration_secs: u32 },
}

/// Decide whether a submitted form starts a repeat series, and at what period.
///
/// Repeating only makes sense for a run with a defined end: an interactive
/// integration is ended by the observer, so there is no moment at which the
/// next one would begin. A repeat value arriving alongside `interactive` is
/// therefore ignored rather than rejected — the browser disables and clears
/// the field when the mode changes, so a value here means a stale or
/// hand-made request, not a user asking for something impossible.
fn resolve_repeat_interval(
    integration_mode: Option<&str>,
    repeat_interval_secs: Option<f64>,
    integration: std::time::Duration,
    is_admin: bool,
) -> Result<Option<std::time::Duration>, RepeatIntervalError> {
    let Some(secs) = repeat_interval_secs else {
        return Ok(None);
    };
    // Admin-only for now. An unattended series can write hundreds of spectra,
    // and for ordinary users the point of the exercise is the hands-on rhythm
    // of pointing and integrating. Enforced here as well as hidden in the
    // page, since hiding a field does not stop a hand-made request.
    if !is_admin {
        debug!("ignoring repeat interval of {secs} s: repeat series are admin-only");
        return Ok(None);
    }
    if integration_mode != Some("fixed") {
        debug!("ignoring repeat interval of {secs} s: not a fixed-duration run");
        return Ok(None);
    }
    if !(secs.is_finite() && (MIN_REPEAT_INTERVAL_SECS..=MAX_REPEAT_INTERVAL_SECS).contains(&secs))
    {
        return Err(RepeatIntervalError::OutOfRange);
    }
    // A period shorter than the integration cannot be delivered: the loop
    // would find the next start already overdue every time and simply run
    // back to back, silently ignoring the number that was asked for. Refuse
    // instead, because the most likely cause is the two fields being filled
    // in the wrong order. Equal values are allowed and are the supported way
    // to ask for continuous coverage — per-cycle overhead makes each start
    // due the moment the previous integration ends.
    if secs + f64::EPSILON < integration.as_secs_f64() {
        return Err(RepeatIntervalError::ShorterThanIntegration {
            integration_secs: integration.as_secs_f64().ceil() as u32,
        });
    }
    Ok(Some(std::time::Duration::from_secs_f64(secs)))
}

/// End any repeat series running on `telescope_id`, and remove it from the
/// registry. A no-op when there is none.
///
/// Called from everything that ends observing — the Stop button, booking
/// handover, guest session end — so a series can never outlive the booking
/// that started it.
pub async fn cancel_repeat_series(state: &AppState, telescope_id: &str) {
    let existing = state.active_repeats.lock().await.remove(telescope_id);
    if let Some(series) = existing {
        series.token.cancel();
        info!("Cancelled the repeat series on {telescope_id}");
    }
}

/// The repeat series running on `telescope_id`, if any.
pub async fn active_repeat_series(state: &AppState, telescope_id: &str) -> Option<RepeatSeries> {
    state.active_repeats.lock().await.get(telescope_id).cloned()
}

/// Keep starting fixed-duration integrations on `telescope_id` every
/// `interval`, until something ends the series.
///
/// The period is start-to-start, matching how observers describe a cadence
/// ("a spectrum every 30 s") and, more practically, keeping sample times
/// evenly spaced regardless of how long each integration and its overhead
/// take. An integration that outlasts its period does not queue up a backlog:
/// the next cycle simply starts immediately.
///
/// Ends when the series token is cancelled, when the antenna is no longer
/// tracking — which is what happens when the target sets below the elevation
/// limit, and is the natural end of an unattended run — or when the receiver
/// cannot be configured.
#[allow(clippy::too_many_arguments)]
async fn repeat_observation_series(
    state: AppState,
    telescope: Arc<dyn Telescope>,
    telescope_id: String,
    receiver_configuration: ReceiverConfiguration,
    max_duration: std::time::Duration,
    interval: std::time::Duration,
    user: User,
    series_token: CancellationToken,
    next_start_unix_ms: Arc<AtomicI64>,
) {
    let mut cycle_start = tokio::time::Instant::now();
    let mut completed: u64 = 0;

    loop {
        // The first integration was already started by `start_observe`, so
        // this waits out that one before starting the second.
        if let Some(token) = telescope.current_integration_token().await {
            tokio::select! {
                _ = series_token.cancelled() => break,
                _ = monitor_integration(
                    telescope.clone(),
                    token,
                    max_duration,
                    state.database_connection.clone(),
                    user.clone(),
                    state.tle_cache.clone(),
                    telescope_id.clone(),
                ) => {}
            }
            completed += 1;
        }

        if series_token.is_cancelled() {
            break;
        }

        // A target that has set is the ordinary way an unattended series
        // ends. Stopping here rather than retrying avoids filling the archive
        // with failed starts for the rest of the booking.
        match telescope.get_info().await {
            Ok(info) if info.status != TelescopeStatus::Tracking => {
                info!(
                    "Ending the repeat series on {telescope_id} after {completed} integration(s): \
                     antenna is no longer tracking (status {:?})",
                    info.status
                );
                break;
            }
            Err(err) => {
                warn!(
                    "Ending the repeat series on {telescope_id} after {completed} \
                     integration(s): cannot read telescope info: {err}"
                );
                break;
            }
            Ok(_) => {}
        }

        // Sleep to the next start boundary. `checked_duration_since` is zero
        // when the cycle already overran, so a slow integration is followed
        // immediately by the next rather than accumulating drift.
        cycle_start += interval;

        // Publish the due time so the observe page can count down to it. The
        // page has no other way to tell "waiting between cycles" from "not
        // observing" — the telescope reports no measurement in progress in
        // both cases.
        let wait = cycle_start.saturating_duration_since(tokio::time::Instant::now());
        next_start_unix_ms.store(
            Utc::now().timestamp_millis() + wait.as_millis() as i64,
            Ordering::Relaxed,
        );

        tokio::select! {
            _ = series_token.cancelled() => break,
            _ = tokio::time::sleep_until(cycle_start) => {}
        }

        // Back to integrating: zero means "running", not "due now".
        next_start_unix_ms.store(0, Ordering::Relaxed);

        if let Err(err) = telescope
            .set_receiver_configuration(receiver_configuration)
            .await
        {
            warn!(
                "Ending the repeat series on {telescope_id} after {completed} integration(s): \
                 could not start the next integration: {err}"
            );
            break;
        }
    }

    deregister_series(&state.active_repeats, &telescope_id, &next_start_unix_ms).await;
    info!("Repeat series on {telescope_id} ended after {completed} integration(s)");
}

/// Take this series out of the registry now that its supervisor has stopped.
///
/// Skipped when a later series has already replaced this one: removing that
/// entry would strand it, still running but invisible to the Stop button.
/// Identity is the shared countdown cell, which every series allocates for
/// itself — comparing cancellation instead used to leave the entry behind
/// whenever a series ended on its own rather than being cancelled (the
/// antenna stopping tracking at sunset, say), and the page went on showing
/// End and refusing to unlock long after the series was over.
async fn deregister_series(
    active_repeats: &Mutex<std::collections::HashMap<String, RepeatSeries>>,
    telescope_id: &str,
    next_start_unix_ms: &Arc<AtomicI64>,
) {
    let mut repeats = active_repeats.lock().await;
    if repeats
        .get(telescope_id)
        .is_some_and(|series| Arc::ptr_eq(&series.next_start_unix_ms, next_start_unix_ms))
    {
        repeats.remove(telescope_id);
    }
}

/// How long the monitor waits for the reported `observation_time` to grow
/// before deciding the integration is stuck and stopping it. Only reached when
/// `get_info()` stops being readable or the measurement loop dies — a healthy
/// run adds a cycle about every second.
///
/// This watches progress rather than total wall-clock time on purpose. The old
/// backstop fired at `max_duration + 60 s`, which cut healthy runs short
/// whenever per-cycle overhead exceeded 10 %: 8192-channel frequency-switched
/// runs on torre and vale (2026-10-30) collected ~565 s of a 600 s request and
/// were stopped as if broken. Long enough to cover the startup wait for a
/// receiver still held by the previous run (`DEVICE_HANDOVER_TIMEOUT`, 30 s)
/// plus opening the USRP and the first cycle.
const PROGRESS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Watch a running integration and stop+save it once it is done, or early if
/// the antenna leaves Tracking (a cable-unwrap slew, or the target sinking out
/// of the elevation range — either way `measure()` would keep averaging
/// off-source samples into the block). Both race the integration's cancellation
/// token, so a manual End or booking handover pre-empts the monitor and it
/// exits without touching a later run.
///
/// The monitor does *not* decide when the integration is long enough: the
/// measurement loop is given the same `max_duration` and ends itself on a cycle
/// boundary (see `measure()`), which is the only place that can hit the target
/// exactly — a cycle is an uninterruptible ~1 s block, so a cancellation from
/// out here lands mid-cycle and either throws that cycle away or, in Raw mode,
/// lets it run to completion a full cycle past the target. The monitor just
/// polls `observation_time` until it covers the request, then persists the
/// result and stops the receiver.
///
/// Because that check reads `get_info()`, a telescope whose info goes unreadable
/// would otherwise never auto-stop. So the monitor also stops a run whose
/// integrated time has not grown for `PROGRESS_TIMEOUT`, however long it has
/// been running: slow is fine, stuck is not.
#[allow(clippy::too_many_arguments)]
async fn monitor_integration(
    telescope: Arc<dyn Telescope>,
    token: tokio_util::sync::CancellationToken,
    max_duration: std::time::Duration,
    db: Arc<Mutex<Connection>>,
    user: User,
    tle_cache: TleCacheHandle,
    telescope_id: String,
) {
    let mut integrated = std::time::Duration::ZERO;
    let mut stall_deadline = tokio::time::Instant::now() + PROGRESS_TIMEOUT;
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            _ = tokio::time::sleep_until(stall_deadline) => {
                warn!(
                    "Stopping integration on {telescope_id}: no progress for {} s, stuck at \
                     {} s of the requested {} s",
                    PROGRESS_TIMEOUT.as_secs(),
                    integrated.as_secs(),
                    max_duration.as_secs()
                );
                stop_and_save_observation(telescope.as_ref(), db.clone(), &user, &tle_cache).await;
                break;
            }
            _ = ticker.tick() => {
                match telescope.get_info().await {
                    Ok(info) if info.status != TelescopeStatus::Tracking => {
                        warn!(
                            "Stopping integration on {telescope_id}: antenna left tracking (status {:?}) mid-integration",
                            info.status
                        );
                        stop_and_save_observation(telescope.as_ref(), db.clone(), &user, &tle_cache).await;
                        break;
                    }
                    // The measurement task has died (e.g. the 8-bit level
                    // snapshot never completed). Nothing more will arrive, so
                    // end the run now and keep what it has, rather than
                    // leaving the telescope busy until PROGRESS_TIMEOUT.
                    Ok(TelescopeInfo {
                        most_recent_error: Some(TelescopeError::ReceiverFailed(reason)),
                        ..
                    }) => {
                        warn!("Stopping integration on {telescope_id}: the receiver failed: {reason}");
                        stop_and_save_observation(telescope.as_ref(), db.clone(), &user, &tle_cache).await;
                        break;
                    }
                    Ok(info) => {
                        let now_integrated = info
                            .latest_observation
                            .as_ref()
                            .map_or(std::time::Duration::ZERO, |obs| obs.observation_time);
                        if now_integrated > integrated {
                            integrated = now_integrated;
                            stall_deadline = tokio::time::Instant::now() + PROGRESS_TIMEOUT;
                        }
                        if integrated >= max_duration {
                            stop_and_save_observation(telescope.as_ref(), db.clone(), &user, &tle_cache).await;
                            break;
                        }
                    }
                    Err(err) => warn!(
                        "Integration monitor could not read info for {telescope_id}: {err}"
                    ),
                }
            }
        }
    }
}

async fn stop_telescope(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection.clone(), &user, &telescope_id).await?
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    touch_if_guest(state.database_connection.clone(), &user).await;
    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    // Through the shared path rather than its own copy of it: this used to
    // inline get_info → stop_integration → save_observation, which meant it
    // missed the timing log every other stop emits and the retry that keeps a
    // spectrum when the telescope's info cannot be read.
    stop_and_save_detached(
        telescope.clone(),
        state.database_connection.clone(),
        user.clone(),
        state.tle_cache.clone(),
    )
    .await;
    telescope.stop().await.map_err(|err| {
        error!("Failed to stop telescope: {err}.");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(error_response(String::new()))
}

fn default_center_freq_mhz() -> f64 {
    1420.4
}

fn default_ref_freq_mhz() -> f64 {
    1417.9
}

fn default_bandwidth_mhz() -> f64 {
    2.5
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

#[derive(Deserialize)]
struct ObserveForm {
    #[serde(default)]
    mode: ObservationMode,
    #[serde(default = "default_center_freq_mhz")]
    center_freq_mhz: f64,
    #[serde(default = "default_ref_freq_mhz")]
    ref_freq_mhz: f64,
    #[serde(default = "default_bandwidth_mhz")]
    bandwidth_mhz: f64,
    #[serde(default = "default_gain_db")]
    gain_db: f64,
    #[serde(default = "default_spectral_channels")]
    spectral_channels: usize,
    #[serde(default = "default_rfi_filter")]
    rfi_filter: bool,
    #[serde(default)]
    integration_mode: Option<String>, // "interactive" (default) or "fixed"
    #[serde(default, deserialize_with = "crate::routes::empty_as_none")]
    integration_time_secs: Option<f64>,
    /// Start a new fixed integration this often, until stopped. `None` runs a
    /// single integration, which is the behaviour when the field is left
    /// empty. Only meaningful in `fixed` mode — an interactive run has no
    /// defined end, so there is nothing to repeat.
    #[serde(default, deserialize_with = "crate::routes::empty_as_none")]
    repeat_interval_secs: Option<f64>,
}

async fn start_observe(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
    Form(form): Form<ObserveForm>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection.clone(), &user, &telescope_id).await?
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    touch_if_guest(state.database_connection.clone(), &user).await;

    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;

    let info = telescope.get_info().await.map_err(|err| {
        error!("Failed to get telescope info: {err}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if info.status != TelescopeStatus::Tracking {
        return Ok(error_response(fl!(
            lang.loader(),
            "observe-error-not-tracking"
        )));
    }
    if info.receiver_connected == Some(false) {
        return Ok(error_response(fl!(
            lang.loader(),
            "observe-error-receiver-unreachable"
        )));
    }

    let (freq_min, freq_max) = if user.is_admin {
        (FREQ_MIN_ADMIN_MHZ, FREQ_MAX_ADMIN_MHZ)
    } else {
        (FREQ_MIN_USER_MHZ, FREQ_MAX_USER_MHZ)
    };
    if form.center_freq_mhz < freq_min as f64 || form.center_freq_mhz > freq_max as f64 {
        return Ok(error_response(fl!(
            lang.loader(),
            "observe-error-center-freq",
            min = freq_min,
            max = freq_max
        )));
    }
    if form.ref_freq_mhz < freq_min as f64 || form.ref_freq_mhz > freq_max as f64 {
        return Ok(error_response(fl!(
            lang.loader(),
            "observe-error-ref-freq",
            min = freq_min,
            max = freq_max
        )));
    }
    if form.gain_db < GAIN_MIN_DB || form.gain_db > GAIN_MAX_DB {
        return Ok(error_response(fl!(
            lang.loader(),
            "observe-error-gain",
            min = GAIN_MIN_DB,
            max = GAIN_MAX_DB
        )));
    }
    if !VALID_BANDWIDTH_MHZ.contains(&form.bandwidth_mhz) {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !VALID_SPECTRAL_CHANNELS.contains(&form.spectral_channels) {
        return Err(StatusCode::BAD_REQUEST);
    }
    // This telescope's own previous run is stopped just below, so it does not
    // count against the new one.
    let in_use_hz = bandwidths_in_use_hz(&state.telescopes, &[telescope_id.as_str()]).await;
    let allowed = widest_bandwidth_allowed_mhz(&in_use_hz);
    if allowed.is_none_or(|allowed| form.bandwidth_mhz > allowed) {
        let second_widest = widest_bandwidth_in_use(&in_use_hz)
            && widest_bandwidth_in_use(&[form.bandwidth_mhz * 1e6]);
        return Ok(error_response(match allowed {
            Some(available) if second_widest => fl!(
                lang.loader(),
                "observe-error-wide-band-busy",
                widest = form.bandwidth_mhz,
                available = available
            ),
            Some(available) => fl!(
                lang.loader(),
                "observe-error-link-budget",
                available = available
            ),
            None => fl!(lang.loader(), "observe-error-link-budget-full"),
        }));
    }
    if form.integration_mode.as_deref() == Some("fixed")
        && let Some(secs) = form.integration_time_secs
        && !(secs.is_finite() && secs > 0.0 && secs <= MAX_INTEGRATION_TIME_SECS)
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    // Open-ended runs fall back to the same ceiling the fixed-duration field is
    // capped at, so every integration ends on its own eventually.
    let max_duration = match (form.integration_mode.as_deref(), form.integration_time_secs) {
        (Some("fixed"), Some(secs)) if secs > 0.0 && secs.is_finite() => {
            std::time::Duration::from_secs_f64(secs)
        }
        _ => std::time::Duration::from_secs_f64(MAX_INTEGRATION_TIME_SECS),
    };

    let repeat_interval = match resolve_repeat_interval(
        form.integration_mode.as_deref(),
        form.repeat_interval_secs,
        max_duration,
        user.is_admin,
    ) {
        Ok(interval) => interval,
        Err(RepeatIntervalError::OutOfRange) => {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-repeat-interval",
                min = (MIN_REPEAT_INTERVAL_SECS as u32),
                max = (MAX_REPEAT_INTERVAL_SECS as u32)
            )));
        }
        Err(RepeatIntervalError::ShorterThanIntegration { integration_secs }) => {
            return Ok(error_response(fl!(
                lang.loader(),
                "observe-error-repeat-too-short",
                integration = integration_secs
            )));
        }
    };

    // Same reap as in `set_target`, for the case where a new run is started on
    // the same pointing without moving in between. Starting while the previous
    // integration is still open is a silent no-op down in
    // `set_receiver_configuration` — no measurement task, no cleared buffer —
    // so the new run has to begin from a genuinely idle receiver.
    stop_and_save_detached(
        telescope.clone(),
        state.database_connection.clone(),
        user.clone(),
        state.tle_cache.clone(),
    )
    .await;

    let receiver_configuration = ReceiverConfiguration {
        integrate: true,
        mode: form.mode,
        center_freq_hz: form.center_freq_mhz * 1e6,
        ref_freq_hz: form.ref_freq_mhz * 1e6,
        bandwidth_hz: form.bandwidth_mhz * 1e6,
        gain_db: form.gain_db,
        spectral_channels: form.spectral_channels,
        rfi_filter: form.rfi_filter,
        // The measurement loop enforces the duration itself, on a cycle
        // boundary. The monitor below only notices that it has finished
        // and saves the result.
        max_duration: Some(max_duration),
    };

    // The model logs "Starting integration on …" without knowing who asked.
    // The user id (never a name: see the privacy page) makes a run, or a
    // burst of them, traceable to a booking from the log alone.
    info!(
        "User {} requested an integration on {telescope_id}: {:?}, {} MHz, {} channels, {} s",
        user.id,
        form.mode,
        form.bandwidth_mhz,
        form.spectral_channels,
        max_duration.as_secs_f64()
    );
    telescope
        .set_receiver_configuration(receiver_configuration)
        .await
        .map_err(|err| {
            error!("Failed to set target {err}.");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    // Monitor the running integration and stop+save it early on two events:
    //   * The antenna loses track (e.g. a cable-unwrap slew swings it far off
    //     target). measure() would otherwise keep averaging off-source samples
    //     into the same block, silently corrupting a long integration, so we
    //     cut it off as soon as status leaves Tracking.
    //   * The integration reaches its length — the requested one in fixed mode,
    //     otherwise the MAX_INTEGRATION_TIME_SECS ceiling.
    // Both race against this integration's cancellation token: if the user
    // clicks End first (or the booking ends) the token fires and the task
    // exits without touching whatever integration may follow.
    //
    // The reap above guarantees the receiver was idle a moment ago, so this
    // token belongs to the run just started rather than to a previous one.
    if let Some(token) = telescope.current_integration_token().await {
        tokio::spawn(monitor_integration(
            telescope.clone(),
            token,
            max_duration,
            state.database_connection.clone(),
            user.clone(),
            state.tle_cache.clone(),
            telescope_id.clone(),
        ));
    }

    // With a repeat period set, a supervisor takes over once this first
    // integration finishes and keeps starting new ones. Registered before
    // returning so the Stop button can find and cancel it.
    if let Some(interval) = repeat_interval {
        // A previous series on this telescope, if any, is ended first: two
        // supervisors starting integrations on one receiver would interleave
        // and neither would produce the cadence it was asked for.
        cancel_repeat_series(&state, &telescope_id).await;
        let series_token = CancellationToken::new();
        // Starts at 0 — an integration is already running, courtesy of the
        // call above.
        let next_start_unix_ms = Arc::new(AtomicI64::new(0));
        state.active_repeats.lock().await.insert(
            telescope_id.clone(),
            RepeatSeries {
                token: series_token.clone(),
                next_start_unix_ms: next_start_unix_ms.clone(),
            },
        );
        tokio::spawn(repeat_observation_series(
            state.clone(),
            telescope.clone(),
            telescope_id.clone(),
            receiver_configuration,
            max_duration,
            interval,
            user.clone(),
            series_token,
            next_start_unix_ms,
        ));
        info!(
            "User {} started a repeat series on {telescope_id}: {} s integration every {} s",
            user.id,
            max_duration.as_secs_f64(),
            interval.as_secs_f64()
        );
    }

    let guest_session = maybe_guest_session_for(&state, &user).await;
    let in_maintenance = fetch_maintenance_set(state.database_connection.clone())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .contains(&telescope_id);
    let content = observe(
        lang,
        telescope.as_ref(),
        in_maintenance,
        user.is_admin,
        &state.weather_cache,
        guest_session.as_ref(),
        active_repeat_series(&state, &telescope_id).await.as_ref(),
    )
    .await?;
    Ok(Html(content).into_response())
}

async fn stop_observe(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection.clone(), &user, &telescope_id).await?
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    touch_if_guest(state.database_connection.clone(), &user).await;

    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;

    // Before stopping the integration, not after: the supervisor reacts to an
    // integration finishing by starting the next one, so cancelling second
    // would race it into launching a fresh run just as the user stops.
    cancel_repeat_series(&state, &telescope_id).await;

    stop_and_save_detached(
        telescope.clone(),
        state.database_connection.clone(),
        user.clone(),
        state.tle_cache.clone(),
    )
    .await;
    // The stop itself is timed inside `stop_and_save_observation`; this covers
    // everything the response still needs after it, so the two together
    // account for the request the "slow request" line reports.
    let render_started = Instant::now();
    let guest_session = maybe_guest_session_for(&state, &user).await;
    let in_maintenance = fetch_maintenance_set(state.database_connection.clone())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .contains(&telescope_id);
    let content = observe(
        lang,
        telescope.as_ref(),
        in_maintenance,
        user.is_admin,
        &state.weather_cache,
        guest_session.as_ref(),
        active_repeat_series(&state, &telescope_id).await.as_ref(),
    )
    .await?;
    let render_ms = render_started.elapsed().as_millis();
    if render_ms > 100 {
        info!("Stop timing on {telescope_id}: page render {render_ms} ms");
    }
    Ok(Html(content))
}

async fn get_observe(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    if !is_authorized_for_telescope(state.database_connection.clone(), &user, &telescope_id).await?
    {
        return Ok(Redirect::to(&format!("/observe/{telescope_id}/not-available")).into_response());
    }
    let maintenance = fetch_maintenance_set(state.database_connection.clone())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let in_maintenance = maintenance.contains(&telescope_id);
    if in_maintenance && !user.is_admin {
        return Ok(Redirect::to(&format!("/observe/{telescope_id}/maintenance")).into_response());
    }

    let telescope = state
        .telescopes
        .get(&telescope_id)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    let guest_session = maybe_guest_session_for(&state, &user).await;
    let content = observe(
        lang,
        telescope.as_ref(),
        in_maintenance,
        user.is_admin,
        &state.weather_cache,
        guest_session.as_ref(),
        active_repeat_series(&state, &telescope_id).await.as_ref(),
    )
    .await?;
    let content = if headers.get("hx-request").is_some() {
        content
    } else {
        render_main(Some(user), lang, content)
    };
    Ok(Html(content).into_response())
}

#[derive(Template)]
#[template(path = "observe_no_booking.html")]
struct NoBookingTemplate {
    lang: Language,
    telescope_id: String,
}

async fn get_observe_not_available(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    Path(telescope_id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    let content = NoBookingTemplate { lang, telescope_id }
        .render()
        .expect("Template rendering should always succeed");
    let content = if headers.get("hx-request").is_some() {
        content
    } else {
        render_main(Some(user), lang, content)
    };
    Ok(Html(content))
}

#[derive(Template)]
#[template(path = "observe_maintenance.html")]
struct ObserveMaintenanceTemplate {
    lang: Language,
    telescope_id: String,
}

async fn get_observe_maintenance(
    Extension(lang): Extension<Language>,
    Extension(user): Extension<Option<User>>,
    Path(telescope_id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let user = user.ok_or(StatusCode::UNAUTHORIZED)?;
    let content = ObserveMaintenanceTemplate { lang, telescope_id }
        .render()
        .expect("Template rendering should always succeed");
    let content = if headers.get("hx-request").is_some() {
        content
    } else {
        render_main(Some(user), lang, content)
    };
    Ok(Html(content))
}

pub const FREQ_MIN_USER_MHZ: u32 = 1350;
// Above the LNA's 1620 MHz recommended range the gain falls steeply (~19 dB
// at 1612, ~5 dB at 1700), but strong sources such as the Sun are still
// visible, and this takes in the OH main lines and all of the Iridium band.
pub const FREQ_MAX_USER_MHZ: u32 = 1700;
pub const FREQ_MIN_ADMIN_MHZ: u32 = 800;
pub const FREQ_MAX_ADMIN_MHZ: u32 = 2300;

// DBSRX2 daughterboard on USRP N210: GC1 (0-73 dB) + BBG (0-15 dB) when
// distributed across all stages via empty-name set_rx_gain.
const GAIN_MIN_DB: f64 = 0.0;
const GAIN_MAX_DB: f64 = 88.0;

// Allowlists mirroring the observe.html <select> options. Values outside
// these sets cannot be produced by the form, so they imply tampering — and
// since `spectral_channels` flows into a `vec![0.0; n]` and `bandwidth_mhz`
// sizes the IQ sample buffer, an unbounded value can OOM-abort the process.
const VALID_BANDWIDTH_MHZ: &[f64] = &[1.0, 2.5, 5.0, 12.5, 25.0];
const VALID_SPECTRAL_CHANNELS: &[usize] = &[64, 128, 256, 512, 1024, 2048, 4096, 8192];

/// Sample data all receivers together may stream, in Mbit/s. Every USRP, and
/// the MD01 controllers too, sit on one switch with a single 1 Gbps link to
/// the server. 800 Mbit/s is ~850 with packet overhead, leaving ~15 % of the
/// link for controller traffic, which shares the switch's queue towards the
/// server and would otherwise be squeezed out. With 8-bit samples at 12.5 and
/// 25 MHz (see `link_load_mbps`) and at most one telescope at 25 MHz (see
/// [`widest_bandwidth_allowed_mhz`]), every combination fits: the worst is
/// 25 + 12.5 + 12.5 MHz, exactly 800 Mbit/s.
pub(crate) const LINK_BUDGET_MBPS: f64 = 800.0;

/// Bandwidths, in Hz, the receivers of all telescopes except `except` are
/// streaming right now, single-dish and interferometry alike. A telescope
/// whose info cannot be read is counted as idle, since there is no way to
/// tell.
pub(crate) async fn bandwidths_in_use_hz(
    telescopes: &crate::models::telescope::TelescopeCollectionHandle,
    except: &[&str],
) -> Vec<f64> {
    let mut in_use = Vec::new();
    for telescope in telescopes.get_all().await {
        if let Ok(info) = telescope.get_info().await
            && info.receiver_configuration.integrate
            && !except.contains(&info.id.as_str())
        {
            in_use.push(info.receiver_configuration.bandwidth_hz);
        }
    }
    in_use
}

/// Total link load of receivers streaming at `bandwidths_hz`, in Mbit/s.
pub(crate) fn link_load_of(bandwidths_hz: &[f64]) -> f64 {
    bandwidths_hz.iter().copied().map(link_load_mbps).sum()
}

/// True if one of `bandwidths_hz` is the widest selectable bandwidth.
fn widest_bandwidth_in_use(bandwidths_hz: &[f64]) -> bool {
    let widest_hz = VALID_BANDWIDTH_MHZ.iter().copied().fold(0.0, f64::max) * 1e6;
    bandwidths_hz.iter().any(|hz| (hz - widest_hz).abs() < 1.0)
}

/// True if adding `load_mbps` to `in_use_mbps` stays within the link budget.
/// The small tolerance keeps exact fits such as 400 + 400 from being refused
/// by float rounding.
pub(crate) fn fits_link_budget(load_mbps: f64, in_use_mbps: f64) -> bool {
    load_mbps + in_use_mbps <= LINK_BUDGET_MBPS + 1e-6
}

/// Widest bandwidth a new observation may use beside receivers already
/// streaming at `in_use_hz`, or `None` when not even the narrowest fits.
/// Every narrower bandwidth is allowed too.
///
/// Only one telescope at a time may use the widest bandwidth (25 MHz, for
/// GNSS). Without that rule two of them would fill the link, and an ordinary
/// 2.5 MHz observation on the third telescope would be refused; with it, the
/// only observation ever turned away is a second one at 25 MHz.
fn widest_bandwidth_allowed_mhz(in_use_hz: &[f64]) -> Option<f64> {
    let in_use_mbps = link_load_of(in_use_hz);
    let widest_taken = widest_bandwidth_in_use(in_use_hz);
    VALID_BANDWIDTH_MHZ
        .iter()
        .copied()
        .filter(|mhz| !(widest_taken && widest_bandwidth_in_use(&[mhz * 1e6])))
        .filter(|mhz| fits_link_budget(link_load_mbps(mhz * 1e6), in_use_mbps))
        .reduce(f64::max)
}
/// Ceiling on a single integration, one booking slot long. Validates the
/// fixed-duration form, fills that field's `max` (via `ObserveTemplate`, so the
/// browser and the backend cannot disagree), and open-ended runs take it as
/// their implicit duration — there is no reason to let clicking Start outlast
/// the longest run a user could have asked for explicitly.
const MAX_INTEGRATION_TIME_SECS: f64 = 3600.0;

/// Bounds on the repeat period.
///
/// The floor keeps a series from becoming a tight loop of receiver
/// reconfigurations: each cycle stops and restarts the receiver and writes a
/// row, so a 1 s period would be mostly overhead. Five seconds is well under
/// any cadence the science needs — solar eclipse monitoring has historically
/// been run at 30 s — while leaving the loop clearly bounded.
const MIN_REPEAT_INTERVAL_SECS: f64 = 5.0;
/// An hour between samples is already far past the point where a repeat
/// series is doing anything a person could not do by hand.
const MAX_REPEAT_INTERVAL_SECS: f64 = 3600.0;

#[derive(Template)]
#[template(path = "observe.html")]
struct ObserveTemplate {
    lang: Language,
    info: TelescopeInfo,
    target_mode: String,
    commanded_x: String,
    commanded_y: String,
    state_html: String,
    in_maintenance: bool,
    is_admin: bool,
    freq_min_mhz: u32,
    freq_max_mhz: u32,
    max_integration_time_secs: u32,
    min_repeat_interval_secs: u32,
    max_repeat_interval_secs: u32,
    gain_min_db: f64,
    gain_max_db: f64,
    wind_warning: bool,
    guest_started_at: Option<i64>,
    guest_last_activity_at: Option<i64>,
    guest_idle_secs: i64,
    guest_ceiling_secs: i64,
}

fn fmt_deg(deg: f64) -> String {
    let s = format!("{:.6}", deg);
    let s = s.trim_end_matches('0');
    let s = s.trim_end_matches('.');
    s.to_string()
}

async fn observe(
    lang: Language,
    telescope: &dyn Telescope,
    in_maintenance: bool,
    is_admin: bool,
    weather_cache: &crate::weather_cache::WeatherCacheHandle,
    guest_session: Option<&GuestSession>,
    repeat: Option<&RepeatSeries>,
) -> Result<String, StatusCode> {
    let info = telescope.get_info().await.map_err(|err| {
        error!("Failed to get info {err}");
        StatusCode::NOT_FOUND
    })?;
    let target_mode = match &info.current_target {
        Some(TelescopeTarget::Equatorial { .. }) => "equatorial",
        Some(TelescopeTarget::Galactic { .. }) => "galactic",
        Some(TelescopeTarget::Horizontal { .. }) => "horizontal",
        Some(TelescopeTarget::Sun) => "sun",
        Some(TelescopeTarget::Satellite { .. }) => "gnss",
        None => "galactic",
    }
    .to_string();
    let (commanded_x, commanded_y) = match info.current_target {
        Some(TelescopeTarget::Equatorial {
            right_ascension,
            declination,
        }) => (
            fmt_deg(right_ascension.to_degrees()),
            fmt_deg(declination.to_degrees()),
        ),
        Some(TelescopeTarget::Galactic {
            longitude,
            latitude,
        }) => (
            fmt_deg(longitude.to_degrees()),
            fmt_deg(latitude.to_degrees()),
        ),
        Some(TelescopeTarget::Horizontal { azimuth, elevation }) => (
            fmt_deg(azimuth.to_degrees()),
            fmt_deg(elevation.to_degrees()),
        ),
        Some(TelescopeTarget::Satellite { norad_id }) => (norad_id.to_string(), String::new()),
        Some(TelescopeTarget::Sun) => (String::new(), String::new()),
        // Idle telescope (fresh booking, no continuation): pre-fill a
        // bright HI-line target in the Galactic disk so a first-time
        // visitor can hit Track and see real signal without first
        // having to know what coordinates to enter.
        None => ("140".to_string(), "0".to_string()),
    };
    let state_html = telescope_state(&info.id, telescope, lang, repeat).await;
    let (freq_min_mhz, freq_max_mhz) = if is_admin {
        (FREQ_MIN_ADMIN_MHZ, FREQ_MAX_ADMIN_MHZ)
    } else {
        (FREQ_MIN_USER_MHZ, FREQ_MAX_USER_MHZ)
    };
    let wind_warning = info
        .wind_warning_ms
        .zip(weather_cache.get())
        .is_some_and(|(limit, w)| w.wind_avg_ms > limit);
    Ok(ObserveTemplate {
        lang,
        info,
        target_mode,
        commanded_x,
        commanded_y,
        state_html,
        in_maintenance,
        is_admin,
        freq_min_mhz,
        freq_max_mhz,
        max_integration_time_secs: MAX_INTEGRATION_TIME_SECS as u32,
        min_repeat_interval_secs: MIN_REPEAT_INTERVAL_SECS as u32,
        max_repeat_interval_secs: MAX_REPEAT_INTERVAL_SECS as u32,
        gain_min_db: GAIN_MIN_DB,
        gain_max_db: GAIN_MAX_DB,
        wind_warning,
        guest_started_at: guest_session.map(|g| g.started_at.timestamp()),
        guest_last_activity_at: guest_session.map(|g| g.last_activity_at.timestamp()),
        guest_idle_secs: crate::models::guest::GUEST_IDLE_RELEASE_SECS,
        guest_ceiling_secs: crate::models::guest::GUEST_SESSION_HARD_CEILING_SECS,
    }
    .render()
    .expect("Template rendering should always succeed"))
}

/// Auto-pick variant for the "Observe now" button on the welcome page.
/// Walks the telescopes in the order `guests.telescope_priority` gives in
/// config — falling back to the display order the rest of the UI uses — and
/// tries each one until `GuestSession::start` succeeds. If every telescope is
/// in maintenance or held, returns a small HTML page explaining the
/// situation with a link back home.
async fn start_guest_session_auto(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if user.is_some() {
        return Redirect::to("/observe").into_response();
    }
    if state.guest_start_limiter.check_and_record(addr.ip()) {
        return guest_start_error_response("rate_limited");
    }
    let mut names = state.telescopes.get_names().await;
    sort_by_preference(&mut names, &state.guest_config.telescope_priority);
    let maintenance = match fetch_maintenance_set(state.database_connection.clone()).await {
        Ok(m) => m,
        Err(_) => return guest_start_error_response("internal"),
    };

    let country = lookup_country(addr.ip());
    let mut all_in_maintenance = true;
    for name in names {
        if maintenance.contains(&name) {
            continue;
        }
        all_in_maintenance = false;
        match GuestSession::start(state.database_connection.clone(), &name, country.clone()).await {
            Ok((_user, gs, session)) => {
                info!(
                    "Guest session {} started (auto-pick): user_id={} telescope={}",
                    gs.id, gs.user_id, gs.telescope_id
                );
                let cookie = session_cookie(&session.token);
                let mut headers = HeaderMap::new();
                headers.insert(
                    SET_COOKIE,
                    cookie.parse().expect("Cookie should be parseable"),
                );
                return (headers, Redirect::to(&format!("/observe/{name}"))).into_response();
            }
            Err(StartError::TelescopeBusy) | Err(StartError::GuestAlreadyActive) => continue,
            Err(StartError::Internal(err)) => {
                error!("Failed to start guest session (auto-pick on {name}): {err:?}");
                return guest_start_error_response("internal");
            }
        }
    }
    if all_in_maintenance {
        guest_start_error_response("all_maintenance")
    } else {
        guest_start_error_response("all_busy")
    }
}

/// Start a guest session for an unauthenticated visitor on the given
/// telescope. Refuses if the telescope is in maintenance, currently held
/// by a real booking, has a real booking starting within the next
/// `GUEST_START_PROTECT_SECS`, or is already held by another guest. On
/// success, sets the session cookie and redirects to the observe page.
async fn start_guest_session(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
    Path(telescope_id): Path<String>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    // Already-logged-in users (real or guest) shouldn't be re-issued a
    // guest cookie. Send them to the regular observe flow.
    if user.is_some() {
        return Redirect::to(&format!("/observe/{telescope_id}")).into_response();
    }
    if state.guest_start_limiter.check_and_record(addr.ip()) {
        return guest_start_error_response("rate_limited");
    }
    // Telescope must exist and not be under maintenance.
    if !state.telescopes.contains_key(&telescope_id).await {
        return guest_start_error_response("not_found");
    }
    let maintenance = match fetch_maintenance_set(state.database_connection.clone()).await {
        Ok(m) => m,
        Err(_) => return guest_start_error_response("internal"),
    };
    if maintenance.contains(&telescope_id) {
        return guest_start_error_response("maintenance");
    }

    let country = lookup_country(addr.ip());
    match GuestSession::start(state.database_connection.clone(), &telescope_id, country).await {
        Ok((user, gs, session)) => {
            info!(
                "Guest session {} started: user_id={} telescope={}",
                gs.id, user.id, gs.telescope_id
            );
            let cookie = session_cookie(&session.token);
            let mut headers = HeaderMap::new();
            headers.insert(
                SET_COOKIE,
                cookie.parse().expect("Cookie should be parseable"),
            );
            (headers, Redirect::to(&format!("/observe/{telescope_id}"))).into_response()
        }
        Err(StartError::TelescopeBusy) => guest_start_error_response("busy"),
        Err(StartError::GuestAlreadyActive) => guest_start_error_response("guest_active"),
        Err(StartError::Internal(err)) => {
            error!("Failed to start guest session: {err:?}");
            guest_start_error_response("internal")
        }
    }
}

/// Bounce a failed guest-start back to the welcome page with a query
/// param the index handler turns into a styled banner. Keeps the user
/// on familiar ground rather than dropping them on a bare error page.
fn guest_start_error_response(reason: &str) -> Response {
    Redirect::to(&format!("/?guest_error={reason}")).into_response()
}

/// Lightweight status probe for the guest banner JS. Returns 200 OK
/// while the caller's guest session is active, 410 Gone otherwise (no
/// guest session, or it has ended). The page polls this every few
/// seconds so a server-side end (idle / ceiling / preempted) — which
/// the rest of the page wouldn't otherwise notice — triggers a clean
/// reload to the welcome page.
async fn get_guest_status(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
) -> Response {
    let active = match user {
        Some(u) if u.provider == "guest" => {
            GuestSession::fetch_active_for_user(state.database_connection, u.id)
                .await
                .ok()
                .flatten()
                .is_some()
        }
        _ => false,
    };
    if active {
        StatusCode::OK.into_response()
    } else {
        StatusCode::GONE.into_response()
    }
}

/// Explicit "End session" from the guest banner or main-nav button.
/// Stops the telescope cleanly, clears the cached spectrum, and marks
/// the guest_session row ended via the shared `guest_monitor::end_session`
/// helper. Same shutdown order as idle / ceiling / preempted ends, so
/// the next visitor never inherits the previous guest's tracking
/// target or last-seen spectrum.
async fn end_guest_session(
    Extension(user): Extension<Option<User>>,
    State(state): State<AppState>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/").into_response();
    };
    if user.provider != "guest" {
        return Redirect::to("/").into_response();
    }
    let active =
        match GuestSession::fetch_active_for_user(state.database_connection.clone(), user.id).await
        {
            Ok(Some(gs)) => gs,
            _ => return Redirect::to("/").into_response(),
        };
    crate::guest_monitor::end_session(&state, &active, EndReason::User).await;
    // The session row is deleted by GuestSession::end, so the cookie is
    // now backed by nothing — proactively clear it on this response too.
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        clear_session_cookie()
            .parse()
            .expect("Cookie should be parseable"),
    );
    (headers, Redirect::to("/?guest_ended=user")).into_response()
}

/// Parse a coordinate typed in degrees. Rust's float parser accepts "NaN"
/// and "inf", which would slip past every range check, so only finite
/// values count.
fn parse_degrees(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::mock_telescope::{MockTelescope, direction, mock_info, observed_for};
    use crate::models::telescope_types::TelescopeStatus;
    use std::future::Future;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn parse_degrees_rejects_non_finite() {
        assert_eq!(parse_degrees("12.5"), Some(12.5));
        assert_eq!(parse_degrees(" -3 "), Some(-3.0));
        assert_eq!(parse_degrees("NaN"), None);
        assert_eq!(parse_degrees("inf"), None);
        assert_eq!(parse_degrees("-infinity"), None);
        assert_eq!(parse_degrees("abc"), None);
    }

    /// What the mock telescope reports to the integration monitor. None of
    /// these states can be produced by FakeTelescope: its own `set_target`
    /// stops any integration and it never autonomously slews or drops offline.
    enum Reports {
        /// Antenna has left the target mid-integration.
        Slewing,
        /// Holds track, one more second of integration on every poll — a
        /// stand-in for `measure()`'s cycle loop, which is what actually
        /// decides a run has reached its requested length.
        Tracking,
        /// Holds track but gains only one second per two polls: per-cycle
        /// overhead doubling the wall-clock time, far worse than anything seen.
        SlowTracking,
        /// Holds track and integrates normally until `after` seconds, then
        /// stops gaining, as when the measurement loop dies mid-run.
        StallsAfter(u64),
        /// `get_info` always fails, as when the controller connection drops.
        Nothing,
        /// Integrates normally until `after` seconds, then reports a receiver
        /// failure, as when the measurement task dies.
        ReceiverFailsAfter(u64),
    }

    /// A telescope whose reported integration time grows by one second per
    /// poll, so the monitor's "has it integrated long enough yet" check has
    /// something to advance against.
    fn reporting(reports: Reports) -> Arc<MockTelescope> {
        MockTelescope::new(move |polls| {
            if matches!(reports, Reports::Nothing) {
                return Err(TelescopeError::TelescopeNotConnected);
            }
            // First poll reports nothing integrated yet, then one second more
            // each time — so a request for N seconds cannot be satisfied
            // before poll N + 1.
            let integrated = match reports {
                Reports::SlowTracking => polls / 2,
                Reports::StallsAfter(after) | Reports::ReceiverFailsAfter(after) => {
                    polls.min(after)
                }
                _ => polls,
            };
            let most_recent_error = match reports {
                Reports::ReceiverFailsAfter(after) if polls >= after => Some(
                    TelescopeError::ReceiverFailed("level snapshot incomplete".to_string()),
                ),
                _ => None,
            };
            Ok(TelescopeInfo {
                most_recent_error,
                status: match reports {
                    Reports::Slewing => TelescopeStatus::Slewing,
                    _ => TelescopeStatus::Tracking,
                },
                commanded_horizontal: Some(direction(0.0, 1.0)),
                current_horizontal: Some(direction(3.0, 1.0)),
                measurement_in_progress: true,
                latest_observation: Some(observed_for(std::time::Duration::from_secs(integrated))),
                ..mock_info()
            })
        })
    }

    fn dur(v: f64) -> std::time::Duration {
        std::time::Duration::from_secs_f64(v)
    }

    // All receivers share one 1 Gbps link. With 8-bit samples at 12.5 and
    // 25 MHz and only one telescope at 25 MHz at a time, everything else fits.
    #[test]
    fn only_a_second_wide_band_observation_is_ever_refused() {
        let hz = |mhz: &[f64]| mhz.iter().map(|m| m * 1e6).collect::<Vec<_>>();
        assert_eq!(widest_bandwidth_allowed_mhz(&[]), Some(25.0));
        assert_eq!(widest_bandwidth_allowed_mhz(&hz(&[12.5, 12.5])), Some(25.0));
        // With 25 MHz taken, the third telescope gets anything else.
        assert_eq!(widest_bandwidth_allowed_mhz(&hz(&[25.0])), Some(12.5));
        assert_eq!(widest_bandwidth_allowed_mhz(&hz(&[25.0, 12.5])), Some(12.5));
        // The worst case, 25 + 12.5 + 12.5, fills the budget exactly.
        assert_eq!(link_load_of(&hz(&[25.0, 12.5, 12.5])), LINK_BUDGET_MBPS);
        // Every ordinary bandwidth fits beside any mix the others can have.
        for others in [[25.0, 12.5], [12.5, 12.5], [25.0, 5.0], [2.5, 2.5]] {
            let allowed = widest_bandwidth_allowed_mhz(&hz(&others));
            assert!(allowed >= Some(12.5), "{others:?} left only {allowed:?}");
        }
    }

    #[test]
    fn wide_bandwidths_use_eight_bit_samples() {
        use crate::models::telescope_types::sample_bits;
        for mhz in [1.0, 2.5, 5.0] {
            assert_eq!(sample_bits(mhz * 1e6), 16, "{mhz} MHz");
        }
        for mhz in [12.5, 25.0] {
            assert_eq!(sample_bits(mhz * 1e6), 8, "{mhz} MHz");
        }
        assert_eq!(link_load_mbps(2.5e6), 80.0);
        assert_eq!(link_load_mbps(25e6), 400.0);
    }

    #[test]
    fn no_repeat_field_means_a_single_integration() {
        assert!(
            resolve_repeat_interval(Some("fixed"), None, dur(2.0), true)
                .expect("valid")
                .is_none()
        );
    }

    #[test]
    fn a_repeat_interval_is_accepted_in_fixed_mode() {
        let interval = resolve_repeat_interval(Some("fixed"), Some(30.0), dur(2.0), true)
            .expect("30 s is within range")
            .expect("a series should be requested");
        assert_eq!(interval, std::time::Duration::from_secs(30));
    }

    /// A period shorter than the integration cannot be delivered — the loop
    /// would find every start already overdue and run back to back, quietly
    /// ignoring the number entered. The likeliest cause is the integration
    /// time and the interval being filled in the wrong order, so it is worth
    /// saying so rather than silently doing something else.
    #[test]
    fn a_repeat_interval_shorter_than_the_integration_is_refused() {
        assert!(matches!(
            resolve_repeat_interval(Some("fixed"), Some(10.0), dur(30.0), true),
            Err(RepeatIntervalError::ShorterThanIntegration {
                integration_secs: 30
            })
        ));
    }

    /// Equal is allowed, and is the supported way to ask for continuous
    /// coverage: per-cycle overhead means the next start is already due when
    /// the previous integration ends, so cycles run back to back.
    #[test]
    fn a_repeat_interval_equal_to_the_integration_is_allowed() {
        assert_eq!(
            resolve_repeat_interval(Some("fixed"), Some(30.0), dur(30.0), true)
                .expect("equal should be accepted"),
            Some(dur(30.0))
        );
    }

    /// The comparison must not trip on float representation: a 2.5 s
    /// integration repeated every 2.5 s is the same number twice.
    #[test]
    fn fractional_equal_values_are_not_rejected_by_rounding() {
        assert!(
            resolve_repeat_interval(Some("fixed"), Some(7.5), dur(7.5), true)
                .expect("equal fractional values should be accepted")
                .is_some()
        );
    }

    /// Repeat series are admin-only for now: an unattended run can write
    /// hundreds of spectra, and for ordinary users the hands-on rhythm of
    /// pointing and integrating is the point. Hiding the field in the page is
    /// not enough on its own — a hand-made request must be refused too.
    #[test]
    fn a_repeat_interval_is_ignored_for_non_admins() {
        assert!(
            resolve_repeat_interval(Some("fixed"), Some(30.0), dur(2.0), false)
                .expect("valid")
                .is_none(),
            "a non-admin request should not start a series"
        );
    }

    /// An interactive run has no defined end, so there is nothing to repeat.
    /// Ignored rather than rejected: the page clears the field when the mode
    /// changes, so a value here is a stale request, not a user request.
    #[test]
    fn a_repeat_interval_is_ignored_outside_fixed_mode() {
        for mode in [Some("interactive"), None] {
            assert!(
                resolve_repeat_interval(mode, Some(30.0), dur(2.0), true)
                    .expect("valid")
                    .is_none(),
                "{mode:?} should not start a series"
            );
        }
    }

    /// The floor matters: without it a one-second period would spend the run
    /// reconfiguring the receiver rather than integrating.
    #[test]
    fn out_of_range_repeat_intervals_are_refused() {
        for secs in [
            0.0,
            -5.0,
            MIN_REPEAT_INTERVAL_SECS - 0.1,
            MAX_REPEAT_INTERVAL_SECS + 0.1,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(
                resolve_repeat_interval(Some("fixed"), Some(secs), dur(1.0), true).is_err(),
                "{secs} should be refused"
            );
        }
    }

    #[test]
    fn the_range_bounds_themselves_are_allowed() {
        for secs in [MIN_REPEAT_INTERVAL_SECS, MAX_REPEAT_INTERVAL_SECS] {
            assert!(
                resolve_repeat_interval(Some("fixed"), Some(secs), dur(1.0), true)
                    .expect("bound should be valid")
                    .is_some()
            );
        }
    }

    /// Runs the monitor to completion against `telescope`, giving up after an
    /// An in-memory archive with the user the observation is filed against.
    async fn archive() -> Arc<Mutex<Connection>> {
        let mut connection = Connection::open_in_memory().expect("in-memory sqlite");
        crate::database::apply_migrations(&mut connection).expect("migrations should apply");
        connection
            .execute(
                "INSERT INTO user (id, username, provider) VALUES (1, 'observer', 'local')",
                [],
            )
            .expect("test user should insert");
        Arc::new(Mutex::new(connection))
    }

    async fn rows(connection: &Arc<Mutex<Connection>>) -> i64 {
        connection
            .lock()
            .await
            .query_row("SELECT COUNT(*) FROM observation", [], |row| row.get(0))
            .expect("count should be queryable")
    }

    fn observer() -> User {
        User {
            id: 1,
            name: "observer".to_string(),
            provider: "local".to_string(),
            is_admin: false,
            timezone: None,
            language: None,
        }
    }

    // The spectrum is lifted out of the telescope before the measurement task
    // is awaited, so for a second or two it exists only inside the request's
    // future. When that future was the request itself, a browser navigating
    // away destroyed the observation and left the telescope stopped — silently,
    // since the code never reached any path that logs. Seen on torre,
    // 2026-08-13. The save has to outlive the request.
    #[tokio::test]
    async fn a_stop_whose_request_is_abandoned_still_saves() {
        let connection = archive().await;
        let mut info = mock_info();
        info.current_target = Some(TelescopeTarget::Galactic {
            longitude: 0.0,
            latitude: 0.0,
        });
        // A stop that yields, as a real one does while it waits out the
        // measurement task. Without that gap there is nothing to interrupt.
        let telescope: Arc<dyn Telescope> =
            MockTelescope::with_slow_stop(Ok(info), std::time::Duration::from_millis(50));

        {
            let mut stopping = Box::pin(stop_and_save_detached(
                telescope.clone(),
                connection.clone(),
                observer(),
                TleCacheHandle::new(),
            ));
            // Exactly one poll, by hand: enough to spawn the work, and no
            // chance for the runtime to finish it. Awaiting anything here
            // instead would hand control back to the runtime, the task would
            // run to completion, and the test would prove nothing.
            let progress = stopping
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()));
            assert!(
                progress.is_pending(),
                "the save should still be in flight when the request is dropped"
            );
        } // the request goes away here, taking its future with it

        for _ in 0..200 {
            if rows(&connection).await == 1 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the abandoned stop never saved its spectrum");
    }

    fn series_with(next_start_unix_ms: Arc<AtomicI64>) -> RepeatSeries {
        RepeatSeries {
            token: CancellationToken::new(),
            next_start_unix_ms,
        }
    }

    // A series that ends by itself must still leave the registry, or the page
    // goes on believing one is running: End stays on the button and the
    // controls stay locked. This is what happened on vale during the eclipse
    // — the Sun set, the antenna stopped tracking, the series ended at
    // 20:55, and the page was still offering End 24 minutes later.
    #[tokio::test]
    async fn a_series_that_ends_on_its_own_leaves_the_registry() {
        let cell = Arc::new(AtomicI64::new(0));
        let repeats = Mutex::new(std::collections::HashMap::from([(
            "vale".to_string(),
            series_with(cell.clone()),
        )]));
        // Nothing is cancelled: the supervisor simply stopped looping.
        deregister_series(&repeats, "vale", &cell).await;
        assert!(
            repeats.lock().await.is_empty(),
            "the finished series should have removed itself"
        );
    }

    // The opposite hazard: a later series has already taken over, and the
    // outgoing supervisor must not delete its entry, which would leave it
    // running with nothing able to stop it.
    #[tokio::test]
    async fn a_replaced_series_leaves_its_successor_alone() {
        let mine = Arc::new(AtomicI64::new(0));
        let successor = Arc::new(AtomicI64::new(0));
        let repeats = Mutex::new(std::collections::HashMap::from([(
            "vale".to_string(),
            series_with(successor.clone()),
        )]));
        deregister_series(&repeats, "vale", &mine).await;
        assert!(
            repeats.lock().await.contains_key("vale"),
            "the successor's registration must survive the old series ending"
        );
    }

    /// Saves `spectra` against a real (in-memory) schema and reports how many
    /// observation rows ended up in the archive.
    async fn saved_rows_for(spectra: &ObservedSpectra) -> i64 {
        let mut connection = Connection::open_in_memory().expect("in-memory sqlite");
        crate::database::apply_migrations(&mut connection).expect("migrations should apply");
        // observation.user_id is a foreign key, and production turns
        // enforcement on, so the row has to exist for the insert to land.
        connection
            .execute(
                "INSERT INTO user (id, username, provider) VALUES (1, 'observer', 'local')",
                [],
            )
            .expect("test user should insert");
        connection
            .execute("PRAGMA foreign_keys = ON", [])
            .expect("foreign keys should be enablable");
        let user = User {
            id: 1,
            name: "observer".to_string(),
            provider: "local".to_string(),
            is_admin: false,
            timezone: None,
            language: None,
        };
        let mut info = mock_info();
        // save_observation refuses a spectrum it cannot file against a target,
        // which would mask the check under test.
        info.current_target = Some(TelescopeTarget::Galactic {
            longitude: 0.0,
            latitude: 0.0,
        });
        let connection = Arc::new(Mutex::new(connection));
        save_observation(
            connection.clone(),
            &user,
            &info,
            spectra,
            &TleCacheHandle::new(),
        )
        .await;
        let connection = connection.lock().await;
        connection
            .query_row("SELECT COUNT(*) FROM observation", [], |row| row.get(0))
            .expect("count should be queryable")
    }

    // A stop landing on an integration that has not completed a cycle yields a
    // spectrum that is still all zeros, and saving it put a 0 s observation in
    // the archive (seen on vale, 2026-08-12, when End raced a repeat cycle
    // that was still opening the USRP).
    #[tokio::test]
    async fn a_zero_length_integration_is_not_saved() {
        assert_eq!(
            0,
            saved_rows_for(&observed_for(std::time::Duration::ZERO)).await,
            "an integration that completed no cycles is not an observation"
        );
    }

    // The guard must be specific to the empty case: a real short run still has
    // to reach the archive.
    #[tokio::test]
    async fn a_short_but_real_integration_is_saved() {
        assert_eq!(
            1,
            saved_rows_for(&observed_for(std::time::Duration::from_secs(1))).await,
            "a completed one second integration should still be saved"
        );
    }

    /// hour of (paused, so instantaneous) time. `false` means it never
    /// returned. A guest user keeps `save_observation` from touching the DB.
    async fn run_monitor(telescope: Arc<MockTelescope>, max_duration: std::time::Duration) -> bool {
        let guest = User {
            id: 1,
            name: "guest".to_string(),
            provider: "guest".to_string(),
            is_admin: false,
            timezone: None,
            language: None,
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(3600),
            monitor_integration(
                telescope,
                CancellationToken::new(),
                max_duration,
                Arc::new(Mutex::new(
                    Connection::open_in_memory().expect("in-memory sqlite"),
                )),
                guest,
                TleCacheHandle::new(),
                "mock".to_string(),
            ),
        )
        .await
        .is_ok()
    }

    // The monitor must stop the integration once the telescope reports it is
    // no longer Tracking, rather than averaging off-source samples into the
    // block for the rest of the run.
    #[tokio::test(start_paused = true)]
    async fn monitor_stops_integration_when_tracking_lost() {
        let telescope = reporting(Reports::Slewing);
        assert!(
            run_monitor(telescope.clone(), std::time::Duration::from_secs(600)).await,
            "monitor should stop the off-target integration and return, not loop"
        );
        assert!(
            telescope.stopped(),
            "monitor should have called stop_integration"
        );
    }

    // A run must not be cut short: the monitor stops only once the telescope
    // reports having integrated at least as long as was asked for. Getting
    // this wrong is what made a 1 s request return "no data" — the old
    // wall-clock deadline fired while the first cycle was still in flight.
    #[tokio::test(start_paused = true)]
    async fn monitor_waits_for_the_full_requested_duration() {
        let telescope = reporting(Reports::Tracking);
        let target_secs = 3;

        assert!(
            run_monitor(
                telescope.clone(),
                std::time::Duration::from_secs(target_secs)
            )
            .await,
            "monitor should stop once the requested duration is covered, not loop"
        );
        // Poll k reports k - 1 seconds integrated, so the target is first met
        // on poll target_secs + 1. Fewer means the monitor stopped the run
        // before the telescope had integrated for as long as was requested.
        let polls_at_stop = telescope.polls_at_stop();
        assert!(
            polls_at_stop > target_secs,
            "monitor stopped after {polls_at_stop} polls, before {target_secs} s had been \
             integrated"
        );
    }

    // The duration check reads get_info(), so a telescope whose info goes
    // unreadable would never reach its target and would integrate until the
    // booking ended. The progress timeout bounds that.
    #[tokio::test(start_paused = true)]
    async fn monitor_stops_integration_when_info_is_unreadable() {
        let telescope = reporting(Reports::Nothing);
        assert!(
            run_monitor(telescope.clone(), std::time::Duration::from_secs(5)).await,
            "monitor should stop an integration whose telescope never reports progress"
        );
        assert!(
            telescope.stopped(),
            "monitor should have called stop_integration"
        );
    }

    // A run that is slow but still gaining time must be left to finish. The old
    // fixed backstop at the requested time + 60 s cut 8192-channel runs on
    // torre and vale off at ~565 s of 600 (2026-10-30).
    #[tokio::test(start_paused = true)]
    async fn monitor_lets_a_slow_but_healthy_run_finish() {
        let telescope = reporting(Reports::SlowTracking);
        let target_secs = 600;
        assert!(
            run_monitor(
                telescope.clone(),
                std::time::Duration::from_secs(target_secs)
            )
            .await,
            "monitor should stop once the requested duration is covered, not loop"
        );
        let polls_at_stop = telescope.polls_at_stop();
        assert!(
            polls_at_stop >= 2 * target_secs,
            "monitor stopped after {polls_at_stop} polls, before {target_secs} s had been \
             integrated at half speed"
        );
    }

    // A run that stops gaining time partway is stuck, and must be stopped
    // rather than left running until the booking ends.
    #[tokio::test(start_paused = true)]
    async fn monitor_stops_integration_that_stalls_midway() {
        let telescope = reporting(Reports::StallsAfter(100));
        assert!(
            run_monitor(telescope.clone(), std::time::Duration::from_secs(600)).await,
            "monitor should stop a stalled integration and return, not loop"
        );
        assert!(
            telescope.stopped(),
            "monitor should have called stop_integration"
        );
        let polls_at_stop = telescope.polls_at_stop();
        assert!(
            polls_at_stop > 100 + PROGRESS_TIMEOUT.as_secs() - 5,
            "monitor gave up after {polls_at_stop} polls, before the progress timeout ran out"
        );
    }

    // A dead measurement task will never add time, so the run must end at
    // once rather than sit out the progress timeout (three times on
    // 2026-11-17, each holding torre for a minute).
    #[tokio::test(start_paused = true)]
    async fn monitor_stops_integration_when_the_receiver_fails() {
        let telescope = reporting(Reports::ReceiverFailsAfter(10));
        assert!(run_monitor(telescope.clone(), std::time::Duration::from_secs(600)).await);
        assert!(
            telescope.stopped(),
            "monitor should have called stop_integration"
        );
        let polls_at_stop = telescope.polls_at_stop();
        assert!(
            polls_at_stop <= 12,
            "monitor took {polls_at_stop} polls to notice the receiver failure"
        );
    }
}
