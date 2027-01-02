//! What one game warns about, including its background work.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use tracing::Level;
use tracing::dispatcher::DefaultGuard;
use tracing_subscriber::Layer as _;
use tracing_subscriber::filter::{EnvFilter, filter_fn};
use tracing_subscriber::layer::SubscriberExt as _;

/// How the names of the parts of the game start, unlike those of what it is built on.
const OWN_TARGETS: &str = "capsule";

#[derive(Clone, Debug, Default)]
struct WarningWriter(Arc<Mutex<Vec<u8>>>);

/// Keeps the subscriber in place for one test.
pub(super) struct WarningLog {
    writer: WarningWriter,
    _guard: DefaultGuard,
}

impl Write for WarningWriter {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).write(text)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps every warning of the game from now on, and shows what `RUST_LOG` asks for.
pub(super) fn listen() -> WarningLog {
    let writer = WarningWriter::default();
    let kept_writer = writer.clone();
    let kept = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .without_time()
        .with_writer(move || kept_writer.clone())
        .with_filter(filter_fn(|metadata| {
            *metadata.level() <= Level::WARN && metadata.target().starts_with(OWN_TARGETS)
        }));
    let filter = EnvFilter::from_default_env().add_directive(Level::WARN.into());
    let shown = tracing_subscriber::fmt::layer()
        .with_test_writer()
        .with_filter(filter);
    let subscriber = tracing_subscriber::registry().with(kept).with(shown);
    WarningLog {
        writer,
        _guard: tracing::subscriber::set_default(subscriber),
    }
}

impl WarningLog {
    /// Takes the warnings kept since the last call, each one once.
    pub(super) fn take(&self) -> Vec<String> {
        let text = std::mem::take(&mut *self.writer.0.lock().unwrap_or_else(PoisonError::into_inner));
        let mut lines: Vec<String> = String::from_utf8_lossy(&text)
            .lines()
            .map(str::to_owned)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }
}

#[test]
fn parallel_games_keep_their_own_warnings_and_those_of_their_loaders() {
    use crate::background::Pending;

    let first = listen();
    tracing::warn!("first game");
    let other = std::thread::spawn(|| {
        let second = listen();
        tracing::warn!("second game");
        Pending::start("test loader", || tracing::error!("second loader"))
            .expect("a loader")
            .wait()
            .expect("a finished load");
        second.take()
    });
    let warnings = other.join().expect("another game");
    assert_eq!(warnings.len(), 2);
    assert!(warnings.iter().any(|line| line.contains("second game")));
    assert!(warnings.iter().any(|line| line.contains("second loader")));
    let warnings = first.take();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("first game"));
    assert!(first.take().is_empty());
}
