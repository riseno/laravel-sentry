//! Jobs and breadcrumbs, which the provider follows through the application's logging. A test's
//! application doesn't install its logging, so each test here installs the provider's layer, as
//! production logging does. They share a file because `tracing` caches whether anyone listens at
//! each call site, which tests without the layer would decide for them.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::foundation::ApplicationBuilder;
use laravel::queue::{Queueable, job};
use laravel::testing::prelude::*;
use sentry::test::TestTransport;

use common::{follow_logging, only};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

#[derive(Debug, thiserror::Error)]
#[error("The card was declined: {0}")]
struct Declined(&'static str);

/// Fails on its only attempt.
#[derive(Queueable)]
struct ChargeOrder {
    order: i64,
}

#[job]
impl ChargeOrder {
    async fn handle(self) -> laravel::Result<()> {
        tracing::info!(order = self.order, "Charging the order");

        Err(Declined("in a queued job").into())
    }
}

/// Fails on each of its three attempts.
#[derive(Queueable)]
struct SyncStock;

#[job(tries = 3)]
impl SyncStock {
    async fn handle(self) -> laravel::Result<()> {
        Err(Declined("by the warehouse").into())
    }
}

async fn pay() -> laravel::Result<&'static str> {
    tracing::info!("Charging the card");
    tracing::debug!("Too quiet for a breadcrumb");

    Err(Declined("stolen").into())
}

#[cfg(feature = "database")]
async fn count() -> laravel::Result<&'static str> {
    let queue = "secret-queue";
    laravel::db::query!("SELECT COUNT(*) FROM jobs WHERE queue = {queue}")
        .scalar::<i64>()
        .await?;

    Err(Declined("after counting").into())
}

/// A database file that no other test of this run uses.
fn database_url() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    format!(
        "sqlite://{}/sentry-{}.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR"),
        NEXT.fetch_add(1, Ordering::SeqCst)
    )
}

fn configure(transport: &Arc<TestTransport>) -> ApplicationBuilder {
    common::configure(transport)
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_env("QUEUE_CONNECTION", "database")
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/pay", pay);
                #[cfg(feature = "database")]
                route.get("/count", count);
            });
        })
        .refresh_database()
}

#[laravel::test]
async fn a_failed_job_is_reported_with_its_job() -> laravel::Result<()> {
    let _logging = follow_logging();
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.scope(async || ChargeOrder { order: 1042 }.dispatch().await)
        .await?;
    app.command("queue:work --stop-when-empty").await;

    let event = only(&transport);
    assert_eq!(
        event.exception.last().unwrap().value.as_deref(),
        Some("The card was declined: in a queued job")
    );
    assert_eq!(event.tags["job"], "logging::ChargeOrder");
    assert_eq!(event.tags["job.queue"], "default");
    assert_eq!(event.tags["job.connection"], "database");
    assert_eq!(event.tags["job.attempt"], "1");
    assert_eq!(event.transaction.as_deref(), Some("logging::ChargeOrder"));
    assert!(event.contexts.contains_key("job"));
    assert!(event.request.is_none());

    let messages: Vec<_> = event
        .breadcrumbs
        .iter()
        .filter_map(|breadcrumb| breadcrumb.message.as_deref())
        .collect();
    assert_eq!(messages, ["Charging the order"]);

    Ok(())
}

#[laravel::test]
async fn a_job_is_reported_once_when_its_last_attempt_fails() -> laravel::Result<()> {
    let _logging = follow_logging();
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.scope(async || SyncStock.dispatch().await).await?;
    app.command("queue:work --stop-when-empty").await;

    let event = only(&transport);
    assert_eq!(event.tags["job"], "logging::SyncStock");
    assert_eq!(event.tags["job.attempt"], "3");

    Ok(())
}

#[laravel::test]
async fn log_lines_at_info_and_above_are_a_requests_breadcrumbs() {
    let _logging = follow_logging();
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.get("/pay").await.assert_server_error();
    app.get("/pay").await.assert_server_error();

    // Each request has breadcrumbs of its own, without Laravel's line for the error itself.
    let events = transport.fetch_and_clear_events();
    assert_eq!(events.len(), 2);
    for event in events {
        let messages: Vec<_> = event
            .breadcrumbs
            .iter()
            .filter_map(|breadcrumb| breadcrumb.message.as_deref())
            .collect();
        assert_eq!(messages, ["Charging the card"]);
    }
}

#[cfg(feature = "database")]
#[laravel::test]
async fn queries_are_breadcrumbs_without_their_values() {
    let _logging = follow_logging();
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.get("/count").await.assert_server_error();

    let event = only(&transport);
    let query = event
        .breadcrumbs
        .iter()
        .find(|breadcrumb| breadcrumb.ty == "query")
        .unwrap_or_else(|| panic!("no query: {:#?}", event.breadcrumbs));
    let sql = query.message.as_deref().unwrap();
    assert!(sql.contains("FROM jobs WHERE queue = "), "{sql}");
    assert_eq!(query.data["connection"], "sqlite");
    let sent = serde_json::to_string(&event).unwrap();
    assert!(!sent.contains("secret-queue"), "a binding was sent: {sent}");
}
