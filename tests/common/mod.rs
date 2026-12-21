//! An application with the provider, whose events go to a test transport instead of Sentry.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_sentry::{SentryConfig, SentryServiceProvider};
use sentry::protocol::{Envelope, EnvelopeItem, Event, MonitorCheckIn};
use sentry::test::TestTransport;

/// Sentry's own test DSN. The `.invalid` domain never resolves.
const DSN: &str = "https://public@sentry.invalid/1";

pub fn configure(transport: &Arc<TestTransport>) -> ApplicationBuilder {
    let transport = Arc::clone(transport);

    Application::configure()
        .for_testing(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/app"))
        .with_env("SENTRY_LARAVEL_DSN", DSN)
        .with_providers(|providers| {
            providers.add(SentryServiceProvider);
        })
        .with_config(move |config, _| {
            config.section_mut::<SentryConfig>().transport = Some(Arc::new(transport));
        })
}

/// A SQLite database file that no other test of this run uses.
pub fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/{}-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        env!("CARGO_CRATE_NAME"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

/// The one event a test expects.
#[track_caller]
pub fn only(transport: &TestTransport) -> Event<'static> {
    let mut events = transport.fetch_and_clear_events();
    assert_eq!(events.len(), 1, "expected one event, got {events:#?}");

    events.remove(0)
}

pub fn check_ins(envelopes: &[Envelope]) -> Vec<MonitorCheckIn> {
    envelopes
        .iter()
        .flat_map(Envelope::items)
        .filter_map(|item| match item {
            EnvelopeItem::MonitorCheckIn(check_in) => Some(check_in.clone()),
            _ => None,
        })
        .collect()
}

/// Installs the provider's logging layer on this thread, which a test's application doesn't.
pub fn follow_logging() -> tracing::subscriber::DefaultGuard {
    use tracing_subscriber::layer::SubscriberExt;

    tracing::subscriber::set_default(tracing_subscriber::registry().with(laravel_sentry::layer()))
}
