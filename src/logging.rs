use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

/// How much log text the in-memory copy keeps. At the usual rate of about
/// 1 MB a week this covers many months; beyond it the oldest lines go.
/// The admin page states this size in words; change it there too.
pub const LOG_BUFFER_CAP_BYTES: usize = 64 * 1024 * 1024;

pub fn setup_logging(journald_logging: bool) {
    STARTED.get_or_init(Utc::now);
    // refinery logs "current version: N" at info level, where N is the
    // database migration and not the release. `database::apply_migrations`
    // logs that information itself under a clearer name, so keep only
    // refinery's warnings and errors (e.g. a migration file that no longer
    // matches the applied one).
    let filter = EnvFilter::from_default_env().add_directive(
        "refinery_core=warn"
            .parse()
            .expect("Hardcoded filter directive should parse"),
    );
    if journald_logging {
        let journald_layer = tracing_journald::layer().expect("failed to open journald log");
        tracing_subscriber::registry()
            .with(journald_layer)
            .with(memory_layer())
            .with(filter)
            .init();
    } else {
        tracing_subscriber::registry()
            .with(fmt::layer())
            .with(memory_layer())
            .with(filter)
            .init();
    }
}

/// Also keeps every line in memory, so admins can download the log since
/// this start from the admin page.
fn memory_layer<S>() -> impl tracing_subscriber::Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fmt::layer().with_ansi(false).with_writer(LogBuffer)
}

/// The log lines written since the process started, newest last, holding
/// at most `cap` bytes of text.
struct Lines {
    lines: VecDeque<Arc<str>>,
    bytes: usize,
    cap: usize,
    dropped: u64,
}

impl Lines {
    const fn new(cap: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            cap,
            dropped: 0,
        }
    }

    fn push(&mut self, line: Arc<str>) {
        self.bytes += line.len();
        self.lines.push_back(line);
        while self.bytes > self.cap {
            let Some(old) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= old.len();
            self.dropped += 1;
        }
    }
}

static LINES: Mutex<Lines> = Mutex::new(Lines::new(LOG_BUFFER_CAP_BYTES));
static STARTED: std::sync::OnceLock<DateTime<Utc>> = std::sync::OnceLock::new();

fn lines() -> MutexGuard<'static, Lines> {
    // A panic while holding the lock leaves the buffer consistent enough
    // to keep logging into it.
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A copy of the in-memory log, cheap to take: the lines are shared, so
/// the lock is held only while the list of them is copied.
pub struct LogSnapshot {
    pub started: DateTime<Utc>,
    pub lines: Vec<Arc<str>>,
    pub bytes: usize,
    pub dropped: u64,
}

pub fn snapshot() -> LogSnapshot {
    let started = *STARTED.get_or_init(Utc::now);
    let guard = lines();
    LogSnapshot {
        started,
        lines: guard.lines.iter().cloned().collect(),
        bytes: guard.bytes,
        dropped: guard.dropped,
    }
}

/// Bytes of log text currently held, for showing on the admin page.
pub fn buffered_bytes() -> usize {
    lines().bytes
}

/// Hands the fmt layer one `EventWriter` per log event.
struct LogBuffer;

impl<'a> MakeWriter<'a> for LogBuffer {
    type Writer = EventWriter;

    fn make_writer(&'a self) -> Self::Writer {
        EventWriter(Vec::new())
    }
}

/// Collects one formatted event and stores it as a single line when dropped,
/// so an event is never split however the formatter chunks its writes.
struct EventWriter(Vec<u8>);

impl Write for EventWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EventWriter {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        let line: Arc<str> = String::from_utf8_lossy(&self.0).into();
        lines().push(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> Arc<str> {
        s.into()
    }

    #[test]
    fn keeps_everything_under_the_cap() {
        let mut l = Lines::new(100);
        l.push(line("one\n"));
        l.push(line("two\n"));
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.bytes, 8);
        assert_eq!(l.dropped, 0);
    }

    #[test]
    fn drops_the_oldest_lines_past_the_cap() {
        let mut l = Lines::new(10);
        l.push(line("aaaa\n"));
        l.push(line("bbbb\n"));
        l.push(line("cccc\n"));
        assert_eq!(
            l.lines.iter().map(|s| &**s).collect::<Vec<_>>(),
            ["bbbb\n", "cccc\n"]
        );
        assert_eq!(l.bytes, 10);
        assert_eq!(l.dropped, 1);
    }

    #[test]
    fn a_line_longer_than_the_cap_is_not_kept() {
        let mut l = Lines::new(4);
        l.push(line("too long\n"));
        assert!(l.lines.is_empty());
        assert_eq!(l.bytes, 0);
        assert_eq!(l.dropped, 1);
    }

    #[test]
    fn an_event_becomes_one_line_however_it_is_written() {
        {
            let mut w = EventWriter(Vec::new());
            w.write_all(b"first half, ").unwrap();
            w.write_all(b"second half: buffer-test-marker\n").unwrap();
        }
        let snap = snapshot();
        assert!(
            snap.lines
                .iter()
                .any(|l| &**l == "first half, second half: buffer-test-marker\n")
        );
    }
}
