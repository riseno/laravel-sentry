use std::panic::{self, PanicHookInfo};
use std::sync::Once;

use sentry::Hub;

use crate::errors::report;

/// Reports the panics Laravel doesn't catch, such as one in a thread you spawn, to Sentry.
///
/// Call it first thing in `main`, before the application is configured:
///
/// ```no_run
/// use std::process::ExitCode;
///
/// fn main() -> ExitCode {
///     laravel_sentry::report_uncaught_panics();
///
///     laravel::Application::configure().run()
/// }
/// ```
///
/// The application installs Laravel's panic hook as it starts, on top of this one. Laravel's hook
/// passes a panic on only when Laravel isn't about to catch it, and Laravel reports the panics it
/// catches, in handlers, jobs and scheduled tasks, as errors. So each panic reaches Sentry once.
/// Called after the application has started, this hook would sit on top of Laravel's and report
/// the caught panics a second time.
///
/// The panic still prints as it did. A panic before the application has started Sentry isn't
/// sent anywhere. Calling it again does nothing.
pub fn report_uncaught_panics() {
    static INSTALLED: Once = Once::new();

    INSTALLED.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            report(info);
            previous(info);
        }));
    });
}

fn report(info: &PanicHookInfo<'_>) {
    let hub = Hub::current();
    let Some(client) = hub.client() else {
        return;
    };
    let place = info
        .location()
        .map(|location| report::at(location.file(), location.line(), location.column()));

    hub.capture_event(report::panic(
        info.payload_as_str().unwrap_or("it panicked"),
        place,
    ));
    // A panic on the main thread ends the process, maybe before the client's thread sends it.
    client.flush(None);
}
