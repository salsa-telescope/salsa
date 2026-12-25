use chrono::{DurationRound, TimeDelta, Utc};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::{COOKIE, SET_COOKIE};

mod binary_wrappers;
pub use binary_wrappers::*;

#[test]
fn can_start_and_stop_backend() {
    SalsaTestServer::spawn();
}

#[test]
fn login_with_unknown_local_user_fails() {
    let server = SalsaTestServer::spawn();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("Should be possible to create reqwest client");

    let res = client
        .post(server.addr() + "/auth/local")
        .form(&[("username", "test"), ("password", "password")])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
    let location = res.headers().get("location").unwrap().to_str().unwrap();
    assert!(
        location.contains("error="),
        "Expected error redirect, got: {location}"
    );
}

#[test]
fn login_with_local_user_possible() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("test", "password");
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("Should be possible to create reqwest client");

    let res = client
        .post(server.addr() + "/auth/local")
        .form(&[("username", &user.username), ("password", &user.password)])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
    assert!(res.headers().contains_key(SET_COOKIE));
}

#[test]
fn login_with_wrong_password_fails() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("test", "password");
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("Should be possible to create reqwest client");

    let res = client
        .post(server.addr() + "/auth/local")
        .form(&[
            ("username", user.username.as_str()),
            ("password", "wrong_password"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
    let location = res.headers().get("location").unwrap().to_str().unwrap();
    assert!(
        location.contains("error="),
        "Expected error redirect, got: {location}"
    );
}

#[test]
fn create_booking_not_logged_in_isnt_allowed() {
    let server = SalsaTestServer::spawn();

    let client = Client::builder().cookie_store(true).build().unwrap();
    let res = client
        .post(server.addr() + "/bookings")
        .form(&[("start_timestamp", "1751331600"), ("telescope", "fake1")])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

#[test]
fn create_booking() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("user", "password");

    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);
    let next_hour = Utc::now()
        .duration_round_up(TimeDelta::hours(1))
        .expect("Should be possible to round up to closest hour")
        .timestamp();
    let res = client
        .post(server.addr() + "/bookings")
        .form(&[
            ("start_timestamp", format!("{}", next_hour).as_str()),
            ("telescope", "fake1"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::OK, res.status());
}

#[test]
fn cant_book_a_past_slot() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("user", "password");

    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);
    // Slot that ended a day ago.
    let past = (Utc::now() - chrono::Duration::days(1)).timestamp();
    let res = client
        .post(server.addr() + "/bookings")
        .form(&[
            ("start_timestamp", format!("{}", past).as_str()),
            ("telescope", "fake1"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::OK, res.status());
    let body = res.text().expect("Should be able to read body");
    assert!(
        body.contains("already ended"),
        "Expected past-slot error in body, got: {body}"
    );
}

#[test]
fn cant_double_book_same_slot() {
    let server = SalsaTestServer::spawn();
    let user_a = server.add_local_user("alice", "password");
    let user_b = server.add_local_user("bob", "password");

    let next_hour = Utc::now()
        .duration_round_up(TimeDelta::hours(1))
        .expect("Should be possible to round up to closest hour")
        .timestamp();
    let form = [
        ("start_timestamp", format!("{}", next_hour)),
        ("telescope", "fake1".to_string()),
    ];

    let client_a = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client_a, &user_a);
    let res_a = client_a
        .post(server.addr() + "/bookings")
        .form(&form)
        .send()
        .expect("Should be able to send request");
    assert_eq!(StatusCode::OK, res_a.status());

    let client_b = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client_b, &user_b);
    let res_b = client_b
        .post(server.addr() + "/bookings")
        .form(&form)
        .send()
        .expect("Should be able to send request");
    assert_eq!(StatusCode::OK, res_b.status());
    let body = res_b.text().expect("Should be able to read body");
    assert!(
        body.contains("already booked"),
        "Expected conflict message in body, got: {body}"
    );
}

#[test]
fn malformed_cookie_is_ignored() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .get(server.addr())
        .header(COOKIE, "a_cookie:thisisnthowitsdone")
        .send()
        .expect("Requst should complete");

    assert_eq!(StatusCode::OK, res.status())
}

#[test]
fn invalid_session_is_200_ok_and_resets_cookie() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .get(server.addr())
        .header(COOKIE, "__Host-session=notavaildsession")
        .send()
        .expect("Request should complete");

    assert_eq!(StatusCode::OK, res.status());
    assert_eq!(
        "__Host-session=deleted; SameSite=Lax; HttpOnly; Secure; Path=/; Max-Age=0",
        res.headers()[SET_COOKIE]
    );
}

#[test]
fn cant_open_websocket_for_spectrum_if_not_logged_in() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .get(server.addr() + "/telescope/fake1/spectrum")
        .header("Connection", "upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Key", "test")
        .header("Sec-WebSocket-Version", "13")
        .send()
        .expect("Request should complete");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

#[test]
fn cant_observe_if_not_logged_in() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .get(server.addr() + "/observe/fake1")
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

#[test]
fn cant_set_target_if_not_logged_in() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .post(server.addr() + "/observe/fake1/set-target")
        .form(&[("x", "42"), ("y", "90"), ("coordinate_system", "galactic")])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

#[test]
fn cant_start_observation_if_not_logged_in() {
    let server = SalsaTestServer::spawn();

    let client = Client::new();
    let res = client
        .post(server.addr() + "/observe/fake1/observe")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("mode=FreqSwitched")
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

// TODO: Test for websocket upgrade without active booking. Requires better db
// support in these tests.

#[test]
fn interferometry_list_redirects_to_login_if_not_logged_in() {
    let server = SalsaTestServer::spawn();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = client
        .get(server.addr() + "/interferometry")
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
    let location = res.headers().get("location").unwrap().to_str().unwrap();
    assert!(
        location.contains("/auth/login"),
        "Expected login redirect, got: {location}"
    );
}

#[test]
fn cant_start_interferometry_if_not_logged_in() {
    let server = SalsaTestServer::spawn();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = client
        .post(server.addr() + "/interferometry/start")
        .form(&[
            ("telescope_a", "fake1"),
            ("telescope_b", "fake2"),
            ("coordinate_system", "sun"),
            ("target_x", "0"),
            ("target_y", "0"),
            ("center_freq_mhz", "1420.4"),
            ("bandwidth_mhz", "2.5"),
            ("spectral_channels", "128"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
}

#[test]
fn cant_stop_interferometry_if_not_logged_in() {
    let server = SalsaTestServer::spawn();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let res = client
        .post(server.addr() + "/interferometry/stop")
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::SEE_OTHER, res.status());
}

#[test]
fn cant_fetch_interferometry_session_data_if_not_logged_in() {
    let server = SalsaTestServer::spawn();
    let client = Client::new();
    let res = client
        .get(server.addr() + "/interferometry/1/data")
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::UNAUTHORIZED, res.status());
}

#[test]
fn cant_start_interferometry_without_active_booking() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("interf_user", "password");
    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);

    let res = client
        .post(server.addr() + "/interferometry/start")
        .form(&[
            ("telescope_a", "fake1"),
            ("telescope_b", "fake2"),
            ("coordinate_system", "sun"),
            ("target_x", "0"),
            ("target_y", "0"),
            ("center_freq_mhz", "1420.4"),
            ("bandwidth_mhz", "2.5"),
            ("spectral_channels", "128"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::FORBIDDEN, res.status());
}

#[test]
fn cant_start_interferometry_with_same_telescope_twice() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("interf_user", "password");
    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);

    let res = client
        .post(server.addr() + "/interferometry/start")
        .form(&[
            ("telescope_a", "fake1"),
            ("telescope_b", "fake1"),
            ("coordinate_system", "sun"),
            ("target_x", "0"),
            ("target_y", "0"),
            ("center_freq_mhz", "1420.4"),
            ("bandwidth_mhz", "2.5"),
            ("spectral_channels", "128"),
        ])
        .send()
        .expect("Should be able to send request");

    assert_eq!(StatusCode::BAD_REQUEST, res.status());
}

/// Book `fake1` for the current and the next hour and point it, so an
/// observation can be started. Returns once the telescope reports it is
/// tracking.
///
/// Two slots, because the telescope is stopped when its booking ends: with only
/// the current hour, a test running across the full hour would fail.
fn book_and_point(server: &SalsaTestServer, client: &Client, azimuth_deg: &str) {
    let this_hour = Utc::now()
        .duration_trunc(TimeDelta::hours(1))
        .expect("Should be possible to round down to closest hour");
    for start in [this_hour, this_hour + TimeDelta::hours(1)] {
        client
            .post(server.addr() + "/bookings")
            .form(&[
                ("start_timestamp", start.timestamp().to_string().as_str()),
                ("telescope", "fake1"),
            ])
            .send()
            .expect("Should be able to book");
    }

    let res = client
        .post(server.addr() + "/observe/fake1/set-target")
        .form(&[
            ("coordinate_system", "horizontal"),
            ("x", azimuth_deg),
            ("y", "30"),
            ("az_offset_deg", "0"),
            ("el_offset_deg", "0"),
        ])
        .send()
        .expect("Should be able to set target");
    assert_eq!(StatusCode::OK, res.status());

    for _ in 0..100 {
        let state = client
            .get(server.addr() + "/telescope/fake1/state")
            .send()
            .expect("Should be able to read state")
            .text()
            .expect("State should be text");
        if state.contains(r#"data-status="Tracking""#) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("Telescope never reached Tracking");
}

fn start_one_second_integration(server: &SalsaTestServer, client: &Client) {
    let res = client
        .post(server.addr() + "/observe/fake1/observe")
        .form(&[
            ("mode", "FreqSwitched"),
            ("center_freq_mhz", "1420.0"),
            ("ref_freq_mhz", "1417.9"),
            ("bandwidth_mhz", "2.5"),
            ("gain_db", "60"),
            ("spectral_channels", "512"),
            ("rfi_filter", "true"),
            ("integration_mode", "fixed"),
            ("integration_time_secs", "1"),
        ])
        .send()
        .expect("Should be able to start observation");
    assert_eq!(StatusCode::OK, res.status());
}

// A blank repeat field means "just the one integration", and the browser
// submits it as `repeat_interval_secs=`. That empty value used to fail form
// deserialization outright, so the request was answered with a 422 and no
// integration ever started — the Start button changed to End, but no data
// arrived. Filling the field in was what made observing work at all.
// Integration time gets the same treatment: it too can be cleared by hand.
#[test]
fn a_blank_repeat_interval_starts_a_single_integration() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("blank_repeat_user", "password");
    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);
    book_and_point(&server, &client, "140");

    let res = client
        .post(server.addr() + "/observe/fake1/observe")
        .form(&[
            ("mode", "FreqSwitched"),
            ("center_freq_mhz", "1420.0"),
            ("ref_freq_mhz", "1417.9"),
            ("bandwidth_mhz", "2.5"),
            ("gain_db", "60"),
            ("spectral_channels", "512"),
            ("rfi_filter", "true"),
            ("integration_mode", "fixed"),
            ("integration_time_secs", "1"),
            ("repeat_interval_secs", ""),
        ])
        .send()
        .expect("Should be able to start observation");
    assert_eq!(StatusCode::OK, res.status());

    std::thread::sleep(std::time::Duration::from_secs(4));
    let saved = server.saved_observations();
    assert_eq!(
        1,
        saved.len(),
        "a blank repeat field should run exactly one integration, got {saved:?}"
    );
}

// The same empty-number-field trap on the visibility planner: clearing the
// coordinate boxes used to answer with a bare 400 instead of the page.
#[test]
fn visibility_page_tolerates_cleared_coordinate_fields() {
    let server = SalsaTestServer::spawn();
    let client = Client::builder().cookie_store(true).build().unwrap();

    let res = client
        .get(server.addr() + "/visibility?coord=galactic&x=&y=&date=2026-08-12")
        .send()
        .expect("Should be able to request the visibility page");
    assert_eq!(StatusCode::OK, res.status());
}

// Consecutive observations must each reach the archive. Starting a new run
// while the previous one is finished but not yet reaped used to be a silent
// no-op: the receiver was still flagged as integrating, so nothing started and
// nothing was saved, losing roughly half of a scan paced this tightly.
#[test]
fn consecutive_observations_are_all_saved() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("scan_user", "password");
    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);
    book_and_point(&server, &client, "120");

    // Paced just under the one second run length, so each Start lands while the
    // previous run is finishing rather than long after it. Ten attempts over
    // eight seconds can yield at most eight completed one second integrations;
    // the silent no-op used to cut that to five.
    let runs = 10;
    for _ in 0..runs {
        start_one_second_integration(&server, &client);
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
    std::thread::sleep(std::time::Duration::from_secs(4));

    let saved = server.saved_observations();
    assert!(
        saved.len() >= 7,
        "tightly paced runs should nearly all reach the archive, got {} of {runs}: {saved:?}",
        saved.len()
    );
    for (_, integration_time_secs) in &saved {
        assert_eq!(
            1.0, *integration_time_secs,
            "each saved run should be a complete one second integration, got {saved:?}"
        );
    }
}

// An integration must be filed under the position it was measured at. Moving
// the telescope while a run is still open used to leave the save until after
// the tracker had taken the new target, so the spectrum was archived against
// the position the dish moved to rather than the one it came from.
#[test]
fn observation_is_saved_against_the_position_it_was_taken_at() {
    let server = SalsaTestServer::spawn();
    let user = server.add_local_user("move_user", "password");
    let client = Client::builder().cookie_store(true).build().unwrap();
    server.login(&client, &user);
    book_and_point(&server, &client, "100");

    start_one_second_integration(&server, &client);
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let res = client
        .post(server.addr() + "/observe/fake1/set-target")
        .form(&[
            ("coordinate_system", "horizontal"),
            ("x", "200"),
            ("y", "30"),
            ("az_offset_deg", "0"),
            ("el_offset_deg", "0"),
        ])
        .send()
        .expect("Should be able to set target");
    assert_eq!(StatusCode::OK, res.status());
    std::thread::sleep(std::time::Duration::from_secs(3));

    let saved = server.saved_observations();
    assert_eq!(1, saved.len(), "the integration should have been saved");
    assert!(
        (saved[0].0 - 100.0).abs() < 0.01,
        "expected the observation to be filed at azimuth 100, where it was measured, got {:?}",
        saved[0].0
    );
}

#[test]
fn static_assets_are_revalidated_rather_than_cached_blindly() {
    // Without Cache-Control, browsers kept serving the previous release's JS
    // for days after a deploy. no-cache makes them ask each time, and an
    // unchanged file is answered with a cheap 304.
    let server = SalsaTestServer::spawn();
    let client = Client::new();

    let res = client
        .get(server.addr() + "/observation_chart.js")
        .send()
        .expect("Should be able to send request");
    assert_eq!(StatusCode::OK, res.status());
    assert_eq!(
        Some("no-cache"),
        res.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
    );
    let last_modified = res
        .headers()
        .get("last-modified")
        .expect("Assets should carry Last-Modified")
        .clone();

    let res = client
        .get(server.addr() + "/observation_chart.js")
        .header("if-modified-since", last_modified)
        .send()
        .expect("Should be able to send request");
    assert_eq!(StatusCode::NOT_MODIFIED, res.status());
}
