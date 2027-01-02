use std::any::Any;
use std::backtrace::Backtrace;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use anyhow::anyhow;
use rfd::{MessageDialog, MessageLevel};
use tracing::error;

const TITLE: &str = "Capsule";

/// Writes in the log every panic, of any thread, with where it comes from.
pub fn report_panics() {
    panic::set_hook(Box::new(|panic| {
        error!("{panic}\n{}", Backtrace::force_capture());
    }));
}

/// Runs the program, a panic being a failure like the others.
///
/// # Errors
/// Fails when the program does, or when it panics.
pub fn run_guarded(run: impl FnOnce() -> anyhow::Result<()>) -> anyhow::Result<()> {
    panic::catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| Err(anyhow!("{}", panic_text(&*panic))))
}

fn panic_text(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("the program has failed")
}

/// Tells the player what has stopped the program and where the log is.
///
/// `has_window` tells whether the player sees the program in a window, and not in a console.
pub fn report_failure(failure: &anyhow::Error, log: Option<&Path>, has_window: bool) {
    error!("stopped: {failure:?}");
    #[cfg(windows)]
    let has_window = has_window || !has_console();
    if has_window {
        let log = log.map_or_else(String::new, |log| format!("\n\n{}", log.display()));
        show(&format!("{failure:#}{log}"));
    }
}

/// Tells what is wrong with the command line, or shows the help it asks for, and gives the code of the end.
pub fn report_usage(usage: &clap::Error) -> i32 {
    #[cfg(windows)]
    if !has_console() {
        show(&usage.to_string());
        return usage.exit_code();
    }
    if let Err(error) = usage.print() {
        eprintln!("cannot print command line help: {error}");
        return 1;
    }
    usage.exit_code()
}

fn show(message: &str) {
    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title(TITLE)
        .set_description(message)
        .show();
}

/// A Windows GUI process can start without standard handles.
#[cfg(windows)]
fn has_console() -> bool {
    use std::io;
    use std::os::windows::io::AsRawHandle;

    !io::stderr().as_raw_handle().is_null()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_a_failure_with_its_text() {
        let failure = run_guarded(|| panic!("a {}", "reason")).expect_err("a failure");
        assert_eq!(failure.to_string(), "a reason");
        assert!(run_guarded(|| Ok(())).is_ok());
    }
}
