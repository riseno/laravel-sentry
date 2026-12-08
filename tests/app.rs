//! The provider inside a booted application, with Sentry replaced by a test transport.

mod common;

use std::sync::Arc;

use laravel::auth::Authenticatable;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::prelude::*;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use laravel::validation::invalid;
use laravel_sentry::{SentryConfig, SentryMonitor};
use sentry::protocol::{IpAddress, MonitorCheckInStatus, MonitorSchedule};
use sentry::test::TestTransport;

use common::{check_ins, only};

#[derive(Debug, thiserror::Error)]
#[error("The card was declined: {0}")]
struct Declined(&'static str);

#[derive(Debug, thiserror::Error)]
#[error("The partner API is down again")]
struct PartnerDown;

#[derive(Debug, Clone)]
struct User {
    id: i64,
    name: String,
    email: String,
}

impl Authenticatable for User {
    type Id = i64;

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

fn sara() -> User {
    User {
        id: 42,
        name: "sara".to_owned(),
        email: "sara@example.com".to_owned(),
    }
}

async fn pay(Params(_order): Params<i64>) -> laravel::Result<&'static str> {
    Err(Declined("stolen").into())
}

async fn panics() -> &'static str {
    panic!("the disk is full")
}

async fn missing() -> laravel::Result<&'static str> {
    Err(laravel::abort(404))
}

async fn invalid() -> laravel::Result<&'static str> {
    invalid!(email => "That email is already invited.");
}

async fn partner() -> laravel::Result<&'static str> {
    Err(PartnerDown.into())
}

async fn fine() -> &'static str {
    "fine"
}

async fn reconcile() -> laravel::Result<()> {
    Ok(())
}

async fn sync_stock() -> laravel::Result<()> {
    Err(Declined("by the warehouse").into())
}

async fn tidy() -> laravel::Result<()> {
    Ok(())
}

fn configure(transport: &Arc<TestTransport>) -> ApplicationBuilder {
    common::configure(transport)
        .with_config(|config, _| {
            config
                .section_mut::<SentryConfig>()
                .user_from(|user: &User| sentry::User {
                    email: Some(user.email.clone()),
                    username: Some(user.name.clone()),
                    ..Default::default()
                });
        })
        .with_errors(|errors, _| {
            errors.dont_report::<PartnerDown>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/panics", panics);
                route.get("/missing", missing);
                route.get("/invite", invalid);
                route.get("/partner", partner);
                route.get("/fine", fine);
            });
            // The `api` group doesn't touch the `Cookie` header, as the `web` group's cookie
            // encryption does, so the headers reach the middleware as sent.
            routing.api(|route| {
                route.get("/orders/{order}/pay", pay);
            });
        })
}

fn get_paid(app: &Application) -> TestRequest {
    app.get("/api/orders/7/pay?coupon=SECRET-COUPON")
        .acting_as(&sara())
        .header("accept", "text/html")
        .header("authorization", "Bearer secret-token")
        .header("proxy-authorization", "Basic secret-proxy")
        .header("cookie", "laravel_session=secret-session")
        .header("x-api-key", "secret-key")
        .header("x-auth-token", "secret-auth")
        .header("x-csrf-token", "secret-csrf")
        .header("x-xsrf-token", "secret-xsrf")
        .header("x-forwarded-for", "203.0.113.5")
        .header("x-request-id", "4bf92f3577b34da6a3ce929d0e0e4736")
}

#[laravel::test]
async fn a_failing_request_is_reported_with_the_request_and_the_user() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    get_paid(&app).await.assert_server_error();

    let event = only(&transport);
    let exception = event.exception.last().unwrap();
    assert!(exception.ty.ends_with("Declined"), "{}", exception.ty);
    assert_eq!(
        exception.value.as_deref(),
        Some("The card was declined: stolen")
    );
    assert_eq!(event.level, sentry::Level::Error);
    assert_eq!(event.environment.as_deref(), Some("testing"));
    assert_eq!(
        event.transaction.as_deref(),
        Some("GET /api/orders/{order}/pay")
    );
    assert_eq!(event.tags["request_id"], "4bf92f3577b34da6a3ce929d0e0e4736");
    assert!(
        event.tags["route"].ends_with("::pay"),
        "{}",
        event.tags["route"]
    );

    let request = event.request.unwrap();
    assert_eq!(request.method.as_deref(), Some("GET"));
    assert_eq!(request.url.unwrap().path(), "/api/orders/7/pay");
    assert_eq!(request.headers["accept"], "text/html");
    assert_eq!(
        request.headers["x-request-id"],
        "4bf92f3577b34da6a3ce929d0e0e4736"
    );

    let user = event.user.unwrap();
    assert_eq!(user.id.as_deref(), Some("42"));
}

#[laravel::test]
async fn personal_data_stays_out_by_default() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    get_paid(&app).await.assert_server_error();

    let event = only(&transport);
    let sent = serde_json::to_string(&event).unwrap();
    // Every credential's value starts with `secret-`.
    for secret in [
        "secret-",
        "203.0.113.5",
        "SECRET-COUPON",
        "sara@example.com",
    ] {
        assert!(!sent.contains(secret), "{secret} was sent: {sent}");
    }

    let user = event.user.unwrap();
    assert_eq!(user.id.as_deref(), Some("42"));
    assert_eq!(
        (user.email, user.username, user.ip_address),
        (None, None, None)
    );
    let request = event.request.unwrap();
    for header in ["authorization", "cookie", "x-forwarded-for"] {
        assert!(!request.headers.contains_key(header), "{header} was sent");
    }
}

#[laravel::test]
async fn personal_data_comes_along_when_asked_for_but_credentials_never_do() {
    let transport = TestTransport::new();
    let app = configure(&transport)
        .with_env("SENTRY_SEND_DEFAULT_PII", "true")
        .create();

    get_paid(&app).await.assert_server_error();

    let event = only(&transport);
    let user = event.user.unwrap();
    assert_eq!(user.email.as_deref(), Some("sara@example.com"));
    assert_eq!(user.username.as_deref(), Some("sara"));
    assert!(matches!(user.ip_address, Some(IpAddress::Exact(_))));
    // Laravel drops `X-Forwarded-For` from a client that isn't a trusted proxy, so only the unit
    // tests in `request.rs` see it come along. Credentials, the query string and the body never do.
    let request = event.request.unwrap();
    assert_eq!(request.headers["accept"], "text/html");
    let sent = serde_json::to_string(&request).unwrap();
    for secret in ["secret-", "SECRET-COUPON"] {
        assert!(!sent.contains(secret), "{secret} was sent: {sent}");
    }
    assert!(request.query_string.is_none() && request.data.is_none());
}

#[laravel::test]
async fn expected_outcomes_and_ignored_errors_send_nothing() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.get("/missing").await.assert_status(404);
    app.get("/invite")
        .header("accept", "application/json")
        .await
        .assert_status(422);
    app.get("/partner").await.assert_server_error();

    let events = transport.fetch_and_clear_events();
    assert!(events.is_empty(), "{events:#?}");
}

#[laravel::test]
async fn a_panic_is_reported_with_the_request() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    app.get("/panics")
        .header("x-request-id", "panic-request")
        .await
        .assert_server_error();

    let event = only(&transport);
    assert_eq!(event.level, sentry::Level::Fatal);
    let exception = event.exception.last().unwrap();
    assert_eq!(exception.ty, "panic");
    assert_eq!(exception.value.as_deref(), Some("the disk is full"));
    assert_eq!(exception.mechanism.as_ref().unwrap().handled, Some(false));
    let frame = &exception.stacktrace.as_ref().unwrap().frames[0];
    assert!(frame.filename.as_deref().unwrap().ends_with("app.rs"));
    assert_eq!(event.tags["request_id"], "panic-request");
    assert_eq!(event.request.unwrap().url.unwrap().path(), "/panics");
}

#[laravel::test]
async fn without_a_dsn_nothing_is_sent_and_the_app_still_works() {
    let transport = TestTransport::new();
    let app = configure(&transport)
        .with_env("SENTRY_LARAVEL_DSN", "null")
        .with_env("SENTRY_DSN", "null")
        .create();

    get_paid(&app).await.assert_server_error();
    app.get("/panics").await.assert_server_error();
    app.get("/fine").await.assert_ok().assert_see("fine");
    app.command("sentry:test")
        .await
        .assert_failed()
        .assert_error_output_contains("Sentry is off");

    assert!(transport.fetch_and_clear_envelopes().is_empty());
}

#[laravel::test]
async fn the_test_command_sends_an_event_and_prints_its_id() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    let output = app.command("sentry:test").await;
    output.assert_successful();

    let event = only(&transport);
    assert_eq!(
        event.message.as_deref(),
        Some("This is a test event from laravel-sentry.")
    );
    output.assert_error_output_contains(&event.event_id.to_string());
}

#[laravel::test]
async fn monitored_tasks_check_in_with_crons() {
    let transport = TestTransport::new();
    let app = configure(&transport)
        .with_schedule(|schedule, _| {
            schedule
                .call(reconcile)
                .name("reconcile")
                .every_minute()
                .sentry_monitor();
            schedule
                .call(sync_stock)
                .name("sync stock")
                .every_minute()
                .sentry_monitor_as("warehouse-sync");
            schedule.call(tidy).name("tidy").every_minute();
        })
        .create();

    app.command("schedule:run").await;

    let envelopes = transport.fetch_and_clear_envelopes();
    let check_ins = check_ins(&envelopes);
    let of = |slug: &str| -> Vec<_> {
        check_ins
            .iter()
            .filter(|check_in| check_in.monitor_slug == slug)
            .collect()
    };

    let [started, finished] = of("reconcile")[..] else {
        panic!("expected two check-ins, got {check_ins:#?}");
    };
    assert_eq!(started.status, MonitorCheckInStatus::InProgress);
    assert_eq!(finished.status, MonitorCheckInStatus::Ok);
    assert_eq!(started.check_in_id, finished.check_in_id);
    assert!(finished.duration.is_some());
    assert_eq!(finished.environment.as_deref(), Some("testing"));
    let config = started.monitor_config.as_ref().unwrap();
    assert!(matches!(&config.schedule, MonitorSchedule::Crontab { value } if value == "* * * * *"));
    assert_eq!(config.timezone.as_deref(), Some("UTC"));

    let [started, failed] = of("warehouse-sync")[..] else {
        panic!("expected two check-ins, got {check_ins:#?}");
    };
    assert_eq!(started.status, MonitorCheckInStatus::InProgress);
    assert_eq!(failed.status, MonitorCheckInStatus::Error);
    assert_eq!(started.check_in_id, failed.check_in_id);

    // The task that isn't monitored doesn't check in.
    assert_eq!(check_ins.len(), 4, "{check_ins:#?}");

    // The task's error is reported too.
    let errors: Vec<_> = envelopes
        .iter()
        .filter_map(|envelope| envelope.event())
        .collect();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(
        errors[0].exception.last().unwrap().value.as_deref(),
        Some("The card was declined: by the warehouse")
    );
}

#[laravel::test]
async fn a_task_that_isnt_monitored_sends_no_check_ins() {
    let transport = TestTransport::new();
    let app = configure(&transport)
        .with_schedule(|schedule, _| {
            schedule.call(reconcile).name("reconcile").every_minute();
        })
        .create();

    app.command("schedule:run").await;

    assert!(check_ins(&transport.fetch_and_clear_envelopes()).is_empty());
}

#[test]
fn the_client_is_flushed_and_closed_when_the_application_exits() {
    let transport = TestTransport::new();
    let app = configure(&transport).create();

    let client = sentry::Hub::current().client().unwrap();
    assert!(client.is_enabled());

    drop(app);

    assert!(!client.is_enabled());
}
