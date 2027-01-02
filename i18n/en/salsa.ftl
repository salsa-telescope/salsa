## Navigation (header)

nav-about = About
nav-bookings = Bookings
nav-observe = Observe
nav-observations = Observation archive
nav-support = Support
nav-live = Live status
nav-admin = Admin
nav-login = Login
nav-end-session = End session
nav-account = Account
nav-logout = Log out
footer-privacy = Privacy
footer-accessibility = Accessibility

## Account page

account-heading = Account
account-username = Username
account-provider = Provider
account-user-id = SALSA user ID
account-type = Account type
account-type-admin = Admin
account-type-user = User
account-timezone-label = Timezone
account-timezone-help = Dates and times across SALSA — including the bookings calendar — are shown in this timezone.
account-saved = Saved ✓ — applies as you navigate.
account-language-label = Language
account-language-help = The SALSA interface is shown in this language.
account-feedback-intro = Enjoying SALSA? We'd love to hear about it — what you observed, what surprised you, what you used the data for. Drop us a line at
account-feedback-outro = Stories like that help us prioritise the time we put into the system.
account-delete = Delete account
account-delete-confirm = Are you sure? This will anonymise your account and cancel any upcoming bookings. Past bookings and observations will be retained. If you want to remove your observations, please delete them on the Observations page first.

## Welcome page

welcome-hero-title = Radio astronomy in your browser
welcome-hero-text = Learn radio astronomy with real radio telescopes available for free for anyone to use.
welcome-observe-now = Observe now
welcome-book-telescope = Book a telescope
welcome-create-account = Create an account
welcome-observe-again = Observe again
welcome-try-another = Try another telescope
welcome-telescopes-heading = The SALSA telescopes
welcome-telescopes-text = The SALSA telescopes are available for anyone who wants to try out radio astronomy. They are about 2m in diameter and are part of the Onsala Space Observatory in Sweden.
welcome-experiments-heading = Guided experiments
welcome-experiments-text = Follow guided lab experiments to map the spiral structure of the Milky Way using the 21 cm hydrogen line, track GNSS satellites, or measure the telescope beam pattern using the Sun.
welcome-read-more = Read more
welcome-telescope-photo-alt = One of the two SALSA dish antennas at Onsala Space Observatory.
welcome-spectrum-plot-alt = Plot of the 21 cm hydrogen line spectrum produced by a SALSA observation.

## Guest session banners (welcome page)

guest-error-all-busy = All telescopes are currently in use. Please try again in a few minutes, or create a free account to reserve a time slot.
guest-error-all-maintenance = All telescopes are currently in maintenance. Please try again later.
guest-error-busy = That telescope is currently booked. Please try again later, or create a free account to reserve a time slot.
guest-error-maintenance = That telescope is currently in maintenance. Please try again later.
guest-error-guest-active = Another guest is currently using that telescope. Please try again in a moment.
guest-error-rate-limited = Too many guest sessions started from your address. Please wait a few minutes, or create a free account to reserve a time slot.
guest-error-not-found = Telescope not found.
guest-error-internal = Something went wrong starting the guest session. Please try again.
guest-ended-user-heading = Session ended
guest-ended-user-message = Thanks for trying SALSA.
guest-ended-idle-heading = Session timed out
guest-ended-idle-message = Your guest session ended due to inactivity.
guest-ended-ceiling-heading = 30-minute limit reached
guest-ended-ceiling-message = Your guest session reached the maximum length for unregistered visitors.
guest-ended-preempted-heading = Telescope reserved by another user
guest-ended-preempted-message = Your guest session ended because a registered user booked this telescope.

## Bookings page

bookings-known-issue = Known issue
bookings-upcoming = Upcoming bookings
bookings-export-ics = Export to calendar (.ics)
bookings-observe = Observe
bookings-observe-opens = Observe opens at
bookings-delete = Delete
bookings-delete-confirm = Delete this booking?
bookings-hours-short = h
bookings-more = more
bookings-show-fewer = Show fewer
bookings-weekly-title = Book telescope — weekly view
bookings-prev = Prev
bookings-today = Today
bookings-next = Next
bookings-slots-used = booking slots used
bookings-current-time = Current time:
bookings-legend-free = Free
bookings-legend-mine = My booking
bookings-legend-booked = Booked
bookings-legend-past = Past
bookings-past = Past bookings
bookings-legend-mine-past = My past bookings
bookings-legend-other-past = Past, booked by others
bookings-country = Country
bookings-country-hint = Looked up from your IP address when you booked; the address itself is not stored.
bookings-legend-maintenance = Maintenance
bookings-help-times = All times are shown in your timezone
bookings-help-change = change it on your
bookings-help-profile = profile
bookings-help-click = Click a free slot to book it, and one of your own bookings to cancel it — the legend above shows the colour and pattern of each status.
bookings-select-telescope = Select telescope:
bookings-slot-book = Book
bookings-under-maintenance = is under maintenance
bookings-limit-reached = Booking limit reached
bookings-mine-title = My booking — click to cancel
bookings-mine-active-title = My booking (active now) — click to cancel
bookings-booked-other = Booked by another user
bookings-dst-gap = This hour does not exist in your timezone (daylight-saving change)
bookings-until = Until:
bookings-description = Description
bookings-optional = (optional)
bookings-desc-placeholder = What are you observing?
bookings-close = Close

## Bookings page — strings emitted inside JS string literals in the
## calendar dialog. Keep them free of quotes and apostrophes.
## %tel% and %time% are placeholders filled in by the page JS.

bookings-js-book = Book
bookings-js-cancel = Cancel
bookings-js-slot = slot
bookings-js-slots = slots
bookings-js-confirm-title = Confirm booking
bookings-js-cancel-title = Cancel booking
bookings-js-book-from = Book %tel% from %time%
bookings-js-book-at = Book %tel% at %time%?
bookings-js-cancel-from = Cancel %tel% from %time%
bookings-js-cancel-at = Cancel %tel% at %time%?
bookings-js-booked-by = booked by
bookings-js-cancel-booking = Cancel booking

## Booking errors (routes/booking.rs)

booking-error-slot-ended = Cannot book a slot that has already ended.
booking-error-description-too-long = Description is too long (max { $max } characters).
booking-error-maintenance = { $telescope } is currently under maintenance.
booking-error-limit = You have reached the maximum of { $max } upcoming bookings.
booking-error-already-booked = Slot at { $time } on { $date } is already booked.

## Date format patterns (chrono strftime). Translated so word order can
## differ per language; rendered with the language's chrono locale.

fmt-week-short = %b %d
fmt-week-full = %b %d, %Y
fmt-day-col = %a %d

## Observe page

observe-maintenance-mode = This telescope is currently in maintenance mode.
observe-wind-warning = Strong wind warning: wind speed is above the safe limit. Please stow the telescope and return when the storm has ended. You may still observe, but do so at your own risk.
observe-guest-session = Guest session
observe-guest-ends-in = ends in
observe-guest-tail = or sooner if a registered user books this telescope. Data is not saved, but you can download a finished spectrum with Save CSV below the chart.
observe-save-csv-hint = Available when the integration has stopped
observe-target = Target
observe-coord-galactic = Galactic
observe-coord-equatorial = Equatorial (J2000)
observe-coord-horizontal = Horizontal
observe-coord-sun = Sun
observe-coord-gnss = GNSS
observe-coord-stow = Stow
observe-coord-service = Service
observe-lbl-long = Long. [deg]
observe-lbl-lat = Lat. [deg]
observe-lbl-ra = R.A. [deg]
observe-lbl-dec = Dec. [deg]
observe-lbl-az = Az. [deg]
observe-lbl-el = El. [deg]
observe-satellite = Satellite
observe-loading = Loading...
observe-track = Track
observe-stop = Stop
observe-adv-tracking = Advanced tracking settings
observe-az-offset = Az. offset [deg]
observe-el-offset = El. offset [deg]
observe-min-elevation = Minimum elevation:
observe-recommended = recommended
observe-begin = Begin
observe-end = End
observe-adv-receiver = Advanced receiver settings
observe-integration-time = Integration time
observe-interactive-end = Interactive end
observe-fixed = Fixed:
observe-seconds = seconds
observe-repeat = Repeat every
observe-repeat-hint = Leave empty for a single integration. Repeats until you press End, the booking finishes, or the target sets.
observe-mode = Mode
observe-freq-switched = Freq. switched
observe-raw = Raw
observe-center-freq = Centre freq. [MHz]
observe-ref-freq = Ref. freq. [MHz]
observe-freq-range = Frequency range
observe-bandwidth = Bandwidth
observe-spectral-channels = Spectral channels
observe-rfi-filter = RFI filter (sliding MAD-σ)
observe-enabled = Enabled
observe-disabled = Disabled
observe-live-spectrum = Live spectrum
observe-live-webcam = Live Webcam
observe-webcam-alt = Live webcam feed of the SALSA telescope
observe-webcam-note = Updated every second. No lights — telescopes are not visible after dark but can still be controlled.

## Observe page — strings emitted inside JS string literals. Keep them
## free of quotes and apostrophes.

observe-js-time-left = Time left:
observe-js-booking-ending = Booking ending soon, please stow telescope or extend booking.
observe-js-khz-channel = kHz/channel
observe-js-hz-channel = Hz/channel
observe-js-integrating = Integrating:
observe-js-repeat-next-in = Next in %s s
observe-js-repeat-waiting = Waiting for the next integration
observe-js-repeat-integrating = Integrating
observe-js-integration-time = Integration time:
observe-js-avg-power = Avg. power:
observe-js-stopped-1 = Integration stopped: the telescope moved off the target. The data collected so far has been saved to your
observe-js-archive = observation archive
observe-js-shortly = shortly
observe-js-unless = unless you keep using the controls below
observe-js-max-session = (maximum session length reached)

## Observe errors (routes/observe.rs)

observe-error-select-satellite = Please select a satellite.
observe-error-invalid-coords = Please enter valid coordinates.
observe-error-latitude-range = Galactic latitude and declination must be between -90° and 90°.
observe-error-elevation-range = Target is out of elevation range ({ $min }–{ $max }°).
observe-error-not-tracking = Telescope is not tracking. Please wait until it has reached the target.
observe-error-receiver-unreachable = Receiver is not reachable. Check the receiver address and network connection.
observe-error-link-budget = All receivers share one network link, and the observations running on other telescopes leave room for at most { $available } MHz right now. Choose { $available } MHz or less, or try again later.
observe-error-link-budget-full = All receivers share one network link, and the observations running on other telescopes leave no room for another one right now. Please try again later.
observe-error-wide-band-busy = Only one telescope at a time can observe at { $widest } MHz, and another one already is. Choose { $available } MHz or less, or try again later.
observe-error-center-freq = Centre frequency must be between { $min } and { $max } MHz.
observe-error-ref-freq = Reference frequency must be between { $min } and { $max } MHz.
observe-error-gain = Gain must be between { $min } and { $max } dB.
observe-error-repeat-interval = Repeat interval must be between { $min } and { $max } seconds.
observe-error-repeat-too-short = Repeat interval must be at least as long as the integration time ({ $integration } s).

## Telescope status fragment

state-telescope = Telescope
state-idle = Idle
state-slewing = Slewing
state-tracking = Tracking
state-observing = Observing
state-offline = Offline
state-offline-error = Cannot connect to telescope controller.
state-low-elevation = Low elevation: the telescope is pointed only { $elevation }° above the horizon — the surroundings may block the signal and add noise.
state-obstacle = The telescope is pointed at or close to { $obstacle }, which may block the signal and add noise.
obstacle-ottn = the twin telescope OTTN
obstacle-otts = the twin telescope OTTS
obstacle-25m = the 25 m telescope
obstacle-building = a building
obstacle-hill = a hill
horizon-link = See the local horizon
state-error-elevation-range = target is out of elevation range ({ $min }–{ $max }°)
state-error-io = io error in communication with telescope
state-error-not-connected = telescope is not connected
state-error-not-moving = telescope has not moved for { $seconds } s although commanded to a new position; it may be stuck or without power
state-error-receiver = receiver failed: { $msg }

## Observe landing / no-booking / maintenance pages

observe-landing-none = No active bookings right now.
observe-landing-go-1 = Go to the
observe-landing-bookings = Bookings
observe-landing-go-2 = page to book time on a telescope, then return here when your slot is active.
observe-landing-active = You have active bookings. Select an option below:
observe-landing-with = Observe with
observe-landing-point = Point the telescope, set a target, and record a spectrum.
observe-landing-interferometry = Interferometry
observe-landing-inter-desc = Use two telescopes simultaneously to measure visibility — amplitude and phase — as a function of baseline and frequency.
observe-nobooking-text = Telescope control is not available without a valid booking.
observe-nobooking-link = Go to bookings
observe-maint-heading-1 = Apologies, but telescope
observe-maint-heading-2 = is currently in maintenance mode.
observe-maint-text-1 = It is not available for observing. Check
observe-maint-bookings = bookings
observe-maint-text-2 = to see if another telescope is free. For assistance, please contact
observe-maint-support = support

## Observations archive page. The spectrum-chart controls (Pick ranges,
## Show frequency, Log scale, the chart hint) are rewritten at runtime by
## assets/observation_chart.js and stay English until that is translated.

obs-tab-single = Single-dish
obs-inter-sessions = Interferometry sessions
obs-inter-none = No interferometry sessions yet.
obs-session-singular = session
obs-sessions-plural = sessions
obs-ended = ended
obs-no-end-time = no end time
obs-inter-delete-confirm = Delete this interferometry session and all its visibility data?
obs-my = My observations
obs-none = No observations yet.
obs-list-hint = observations · click to view spectrum · ✕ to delete selected
obs-filter = Filter
obs-filter-from = From
obs-filter-to = To
obs-filter-any-date = All dates
obs-filter-telescope = Telescope
obs-filter-coord = Coordinates
obs-filter-all = All
obs-filter-apply = Apply
obs-filter-none = No observations match the filter.
obs-all-users = All users
obs-user-id = User id
obs-back-pages = Back 5 pages
obs-forward-pages = Forward 5 pages
obs-delete-confirm = Delete this observation?
obs-spectrum = Spectrum
obs-low-elevation = Low elevation: the surroundings may have blocked some of the signal and added noise.
obs-obstacle = The telescope was pointed at or close to { $obstacle }, which may have blocked some of the signal and added noise.
obs-save-png = Save PNG
obs-save-csv = Save CSV
obs-save-fits = Save FITS
obs-export-note = PNG and CSV export the corrected spectrum · FITS always exports raw data
obs-analysis = Analysis
obs-reset-all = Reset all
obs-analysis-note = Analysis is session-only and not saved — take notes of any important findings.
obs-baseline = Baseline
obs-order = Order:
obs-order-linear = 1 (linear)
obs-order-quadratic = 2 (quadratic)
obs-fit = Fit
obs-subtract = Subtract
obs-clear = Clear
obs-gaussian = Gaussian fit
obs-fit-offset = Fit constant offset

## Live status page and fragments

live-webcam-note = Webcam updated every 2 seconds. No lights, so telescopes are not visible after dark, but can still be controlled.
live-webcam-alt = Live webcam feed of the SALSA telescopes (Torre, Vale, Brage)
live-telescope-status = Telescope status
live-guest = Guest
live-position-unavailable = Position unavailable
live-controller = Controller
live-receiver = Receiver
webcam-disabled = Webcam disabled
webcam-offline = Webcam offline — last image { $age }
webcam-updated = Updated { $age }
webcam-unavailable = Webcam unavailable — no image from camera. Please contact support if this problem persists.
age-secs = { $n }s ago
age-mins = { $n }min ago

## Satellite picker. The -js- variants are filled in by page JS with %n%.

satellite-js-unavailable = Satellite positions unavailable — no orbital elements have been downloaded. Please contact support if this problem persists.
satellite-js-stale = Orbital elements are %n% days old — satellite positions may be inaccurate.
satellite-js-none = No satellites available

## Weather fragment. The -js- variants are filled in by page JS with %n%.

weather-heading = Weather at Onsala
weather-temp = Temp
weather-pressure = Press.
weather-humidity = Humid.
weather-wind = Wind
weather-10min-avg = (10min avg)
weather-gust = Gust
weather-lull = lull
weather-gust-suffix = m/s (3s max/min over 10min)
weather-js-age-secs = %n%s ago
weather-js-age-mins = %n%min ago

## Target visibility page

vis-back = Support & documentation
vis-heading = Target visibility
vis-intro-1 = For a given target and date, see when it is above the horizon at the SALSA site (Onsala, Sweden) and therefore observable. The chart shows elevation (left axis) and azimuth (right axis, drawn only while the target is up) across the chosen day, with times in
vis-intro-2 = recommended lower elevation limit set by the ground and surrounding buildings.
vis-coord-system = Coordinate system
vis-coord-equatorial = Equatorial
vis-date = Date
vis-compute = Compute
vis-hover-hint = Hover or tap the chart to read off time, elevation and azimuth.
vis-lbl-elevation = Elevation
vis-lbl-azimuth = Azimuth
vis-threshold-label = { $threshold }° threshold
vis-lbl-glon = Galactic longitude (°)
vis-lbl-glat = Galactic latitude (°)
vis-lbl-ra = Right ascension (°)
vis-lbl-dec = Declination (°)
vis-error-date = Invalid date — use YYYY-MM-DD.
vis-error-coord = Invalid coordinate system.
vis-target-galactic = Galactic { $x }°, { $y }°
vis-target-equatorial = Equatorial { $x }°, { $y }°
vis-title = { $target } on { $date } ({ $tz })
vis-not-above = Not above { $threshold }° at any time. Peak { $max }° at { $peak }.
vis-above = Above { $threshold }° from { $windows }. Max { $max }° at { $peak }.
vis-window-range = { $from } to { $to }
vis-window-join = , and{" "}
vis-axis-utc = UTC time
vis-axis-local = Local time ({ $tz })

## Shared chart scripts (assets/observation_chart.js, observe_chart.js).
## Injected as window.CHART_I18N by the layout; the JS falls back to
## English if a key is missing. Keep values free of quotes.

chart-frequency = Frequency (MHz)
chart-vlsr = VLSR (km/s)
chart-amplitude = Amplitude
chart-linear-scale = Linear scale
chart-log-scale = Log scale
chart-show-frequency = Show frequency
chart-show-vlsr = Show VLSR
chart-done-picking = Done picking
chart-pick-ranges = Pick ranges
chart-pick-peaks = Pick peaks
chart-hint-range-end = Click to set the end of this range
chart-hint-baseline = Click to start a baseline range · click Done when finished
chart-hint-gaussian = Click on peak centres to add Gaussian seeds · click Done when finished
chart-hint-default = Hover to show coordinates · draw a box to zoom · double-click to reset
chart-error-not-enough-points = Not enough data points in selected ranges for this polynomial order.
chart-error-baseline-failed = Baseline fit failed (singular matrix).
chart-error-pick-seed = Pick at least one peak seed first.
chart-error-gaussian-failed = Gaussian fit failed:
chart-range-singular = range
chart-range-plural = ranges
chart-seed-singular = seed
chart-seed-plural = seeds
chart-picking = (picking…)
chart-sun-azel = Sun az/el
chart-gaussian-total = Total of fitted components
chart-at-limit = at limit
chart-empty-spectrum = This spectrum has no data: the receiver dropped data during the run.

## Login page

login-same-method-hint = Always use the same login method to keep access to your bookings and observations.
login-local-summary = Local login (exceptional cases only)
login-local-help = Local accounts are reserved for demonstrations and special cases. Contact SALSA support to request access.
login-invalid-credentials = Invalid username or password.
login-rate-limited = Too many failed attempts. Please try again later.
login-too-many-starts = Too many login attempts have been started from your address. Please wait a few minutes and try again.
login-username = Username
login-password = Password
login-submit = Log in

## Statistics page (/stats). %n% is filled in by the server.

stats-heading = SALSA in numbers
stats-intro = How the telescopes are used. The totals since the start are up to date; the figures for a chosen period cover whole calendar months. No individual users are shown. Bookings and observations by system admins, commonly used for tests or maintenance, are not included in the figures below.
stats-since-start = Since the start
stats-since-start-help = SALSA has existed since the early 2000s. The numbers below reflect the use since the start of this new web-based control system, launched in May 2026.
stats-registered-users = Registered users
stats-registered-users-sub = not counting guests
stats-hours-booked = Hours booked
stats-hours-per-week-average = h per week on average
stats-guest-sessions = Guest sessions
stats-guest-sessions-sub = h in total, via “Observe now”
stats-observations-saved = Observations saved
stats-observations-sub = by logged-in users
stats-no-months-yet = Monthly figures appear here once the first full month has ended.
stats-monthly-heading = Monthly breakdown
stats-monthly-help = Pick a period to see the figures per month, with countries and more details. Only whole calendar months are included.
stats-period = Period
stats-last-month = Last month
stats-last-6-months = Last 6 months
stats-last-12-months = Last 12 months
stats-shortcut-unavailable = Available once there are %n% full months of data
stats-from = From
stats-to = To
stats-show = Show
stats-month = month
stats-months = months
stats-week = week
stats-period-help = Applies to everything below. Whole calendar months only; the current month is added once it has ended.
stats-hours-per-month = Hours booked per month
stats-hours-per-month-help = Booked telescope time, all telescopes together.
stats-countries-heading = Where users are
stats-countries-help = Country is looked up from the connection when a booking or guest session starts. The ten most common countries are listed; the rest are grouped as “Other”, which can be opened to see them all.
stats-users-with-bookings = Users with bookings
stats-users-per-country = Distinct users per country
stats-guest-sessions-per-country = Sessions per country
stats-other = Other
stats-one-country = 1 country
stats-n-countries = %n% countries
stats-no-data = No data in this period.
stats-month-by-month = Month by month
stats-col-month = Month
stats-col-observations = Observations
stats-col-bookings = Bookings
stats-col-hours = Hours booked
stats-col-hours-per-week = Hours / week
stats-col-users = Users with bookings
stats-col-guest-sessions = Guest sessions
stats-col-guest-hours = Guest hours
stats-total = Total
stats-note-admins-title = System admins:
stats-note-admins = their bookings and observations, commonly used for tests or maintenance, are not included anywhere on this page.
stats-note-bookings = a run of back-to-back slots booked by the same user on the same telescope counts as one booking.
stats-note-users = each person is counted once per period, so the total is not the sum of the months.
stats-note-observations = spectra saved by logged-in users. Guest sessions do not save observations, so they are not part of this count.
stats-note-hours-per-week = booked hours divided by the number of weeks in the period, so short and long months compare fairly.
stats-note-guests = anonymous “Observe now” use, counted separately from bookings. Guest hours count finished sessions only, each at most 30 minutes long.
stats-note-months = Months follow UTC.
