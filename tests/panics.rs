//! Panics, with the hook that `main` installs. The hook is process-wide and has to be in place
//! before the first application starts, so these tests have a file of their own.

mod common;

use std::sync::Arc;
use std::thread;

use laravel::testing::prelude::*;
use sentry::Hub;
use sentry::test::TestTransport;

use common::only;

async fn panics() -> &'static str {
    panic!("the disk is full")
}

/// An application in a process whose `main` installed the hook, as `main` does it: before any
/// application starts.
fn create(transport: &Arc<TestTransport>) -> Application {
    laravel_sentry::report_uncaught_panics();

    common::configure(transport)
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/panics", panics);
            });
        })
        .create()
}

#[laravel::test]
async fn a_panic_laravel_catches_is_reported_once() {
    let transport = TestTransport::new();
    let app = create(&transport);

    app.get("/panics").await.assert_server_error();

    // Laravel's error handler reports it, and the hook stays out of it.
    let event = only(&transport);
    let exception = event.exception.last().unwrap();
    assert_eq!(exception.value.as_deref(), Some("the disk is full"));
    assert_eq!(event.tags["route"], "panics::panics");
}

#[laravel::test]
async fn a_panic_in_a_thread_of_its_own_is_reported_once() {
    let transport = TestTransport::new();
    let _app = create(&transport);

    // In an application, a new thread's hub starts from the one `main` set up. A test's thread
    // isn't `main`, so the thread takes the test's hub along.
    let hub = Hub::current();
    let panicked = thread::spawn(move || Hub::run(hub, || panic!("the thread gave up"))).join();
    assert!(panicked.is_err());

    let event = only(&transport);
    assert_eq!(event.level, sentry::Level::Fatal);
    let exception = event.exception.last().unwrap();
    assert_eq!(exception.value.as_deref(), Some("the thread gave up"));
    assert_eq!(exception.mechanism.as_ref().unwrap().handled, Some(false));
    let frame = &exception.stacktrace.as_ref().unwrap().frames[0];
    assert!(frame.filename.as_deref().unwrap().ends_with("panics.rs"));
}
