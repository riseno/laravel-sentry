# laravel-sentry

[Sentry](https://sentry.io) error reporting for [Laravel Rust](https://laravel.com/rust), the counterpart of [sentry/sentry-laravel](https://github.com/getsentry/sentry-laravel) for PHP. The [logging guide](https://laravel.com/rust/docs/logging#sentry) shows how to wire the `sentry` crate in by hand. This crate does that in one service provider, and adds the request, the signed-in user, failed jobs, breadcrumbs, Crons check-ins and a `sentry:test` command.

Requires Rust 1.99 or newer and `laravel-rust` 0.3.0:

```toml
laravel-sentry = "0.2"
```

For `laravel-rust` 0.2, use `laravel-sentry = "0.1"`.

Register the provider in `src/app.rs`:

```rust
.with_providers(|providers| {
    providers.add(laravel_sentry::SentryServiceProvider);
})
```

To report the panics Laravel doesn't catch as well, install the panic hook first thing in `src/main.rs` (see [Panics](#panics)):

```rust
fn main() -> ExitCode {
    laravel_sentry::report_uncaught_panics();

    app::configure().run()
}
```

If your application has a database, turn on the `database` feature for query breadcrumbs. To link errors to the traces Laravel exports, turn on `opentelemetry` too (see [Traces](#traces-over-otlp)):

```toml
laravel-sentry = { version = "0.2", features = ["database", "opentelemetry"] }
```

## Configuration

Copy the DSN from your Sentry project's **Client Keys (DSN)** settings into `.env`:

```ini
SENTRY_LARAVEL_DSN=https://examplePublicKey@o0.ingest.sentry.io/0
SENTRY_RELEASE=4f9c2e1
```

| Variable | Default | What it sets |
| --- | --- | --- |
| `SENTRY_LARAVEL_DSN`, or `SENTRY_DSN` | *none* | The project's DSN. Without one nothing is sent |
| `APP_ENV` | `production` | The environment of every event and check-in |
| `SENTRY_RELEASE` | *none* | The release events are filed under, such as a git SHA |
| `SENTRY_SAMPLE_RATE` | `1` | The share of error events that is sent, from 0 to 1 |
| `SENTRY_TRACES_SAMPLE_RATE` | `0` | The share of transactions you start with the `sentry` crate that is sent. This crate starts none |
| `SENTRY_SEND_DEFAULT_PII` | `false` | Whether events may carry [personal data](#personal-data) |

A DSN or sample rate that doesn't parse stops the application from starting, as any invalid variable does. Without a DSN, the provider only adds `sentry:test`, and logs one warning when the application boots.

`SentryConfig` is an ordinary [configuration section](https://laravel.com/rust/docs/configuration), so `with_config` can change any of it. Two settings can only be made there: [the user](#the-user), and `transport`, which replaces Sentry's API, as in [tests](#testing).

`sentry::init` runs in the provider's `register`, which sees the final configuration, and the container keeps the client's guard for as long as the process runs. When the application exits, after a command or when the server or a queue worker shuts down, the container is dropped with the guard, which sends what is still waiting, for up to two seconds.

## What is reported

The provider registers a reporter with `report_all`, so whatever Laravel's [error handler](https://laravel.com/rust/docs/errors) reports reaches Sentry:

- an error that fails a request with a `5xx`
- a panic in a handler, which Laravel catches: a `fatal` event with the panic's message and place
- a queued job that fails for good, once, with its name, queue, connection and attempt as tags and context. An attempt that will be retried isn't reported
- a scheduled task, command or tick that fails
- an error passed to `laravel::report`

Expected outcomes, such as a `404` or failed validation, aren't reported, because Laravel doesn't report them. Neither are the types you ignore with `errors.dont_report::<T>()`. An event has the error's message and its causes, and the place where it became a Laravel error, or its whole backtrace with `RUST_BACKTRACE=1`.

## Panics

Laravel catches the panics of handlers, jobs and scheduled tasks, and its error handler reports them like any other error. For a panic Laravel doesn't catch, such as one in a thread you spawn, call `laravel_sentry::report_uncaught_panics()` at the start of `main`, before `Application::configure()`, as in [the setup](#laravel-sentry). The hook reports the panic as a `fatal` event with its message and place, waits for it to be sent, and then lets the panic print as before.

Each panic is reported once because of the order of the hooks. The application installs Laravel's panic hook as it starts, on top of this one, and Laravel's hook only passes on the panics it isn't about to catch. Installed after the application has started, the hook would see every panic, and report the ones Laravel catches a second time. That is also why the `sentry` crate's own panic integration stays off.

## Requests

The `capture_request` middleware, which the provider adds to the `web` and `api` groups, gives each request a Sentry scope of its own. Its events carry:

- the method and the URL, without the query string
- the route's pattern as the transaction (`GET /orders/{order}`), and its handler as the `route` tag
- the request ID as the `request_id` tag, the one in the `X-Request-Id` header
- the headers, without [credentials](#personal-data), and without the client's address unless personal data is on
- [the signed-in user](#the-user)

The body is never sent. For a route outside the groups, add the middleware yourself with `.middleware(laravel_sentry::capture_request)`.

## The user

Tell the crate your user type, and each request's events carry the signed-in user's ID:

```rust
use laravel_sentry::SentryConfig;

.with_config(|config, _| {
    config
        .section_mut::<SentryConfig>()
        .user_from(|user: &User| sentry::User {
            email: Some(user.email.clone()),
            username: Some(user.name.clone()),
            ..Default::default()
        });
})
```

The ID is the user's `auth_id` unless the closure sets one. The user is looked up the way `request.user::<User>()` looks them up, once per request, and a handler that loads the user shares the lookup. The guard of `Authenticate::via` runs after the group middleware, so on routes it protects the user is only known from the session.

## Personal data

Credentials are never sent, whatever `SENTRY_SEND_DEFAULT_PII` says. That is `Cookie` and `Set-Cookie`, every header whose name contains `auth`, `token`, `secret`, `password`, `session`, `signature`, `csrf` or `xsrf`, such as `Authorization`, `Proxy-Authorization`, `X-Auth-Token`, `X-CSRF-Token`, `X-XSRF-Token` and `Stripe-Signature`, and every header whose name ends in `key`, such as `X-Api-Key`. The query string and the body are never sent either.

`SENTRY_SEND_DEFAULT_PII` only decides the email, the username and the IP address. With it off, which is the default, an event's user is only their ID, and the headers that carry the client's address are left out: `Forwarded`, `X-Forwarded-For`, `X-Real-IP`, `X-Client-IP`, `CF-Connecting-IP`, `True-Client-IP` and `Fastly-Client-IP`. With it on, the user also has the email and username your closure gives and the client's IP address, and those headers are sent.

Breadcrumbs carry your log lines as you wrote them, so keep secrets out of log messages and fields, as you would for your logs.

## Breadcrumbs

The provider adds `laravel_sentry::layer()` to the application's logging. Each job, scheduled task, command and tick runs in a Sentry scope of its own, as each request does, so an event carries only the breadcrumbs of the work it happened in:

- each line logged at `info` and above, with its fields. Laravel's own line for a reported error is the event, so it isn't a breadcrumb as well
- with the `database` feature, each query, from `db::listen`: its SQL as sent, with placeholders, its connection and its duration, never the values bound to it. Laravel's own bookkeeping queries, such as a worker reserving jobs, are left out

Messages you log at `error` are breadcrumbs, not events. To report an error, pass it to `laravel::report`.

## Scheduled tasks

A task you mark with `sentry_monitor` checks in with [Sentry Crons](https://docs.sentry.io/product/crons/), as `->sentryMonitor()` does in PHP:

```rust
use laravel_sentry::SentryMonitor;

.with_schedule(|schedule, _| {
    schedule
        .command("reports:send")
        .every_minute()
        .sentry_monitor();
    schedule
        .call(prune_users)
        .every_minute()
        .sentry_monitor_as("prune-users");
})
```

Each run checks in `in_progress` as it starts, then `ok` or `error` when it finishes, with its duration. The first check-in creates the monitor, with the task's cron expression in UTC, as the scheduler reads it. `sentry_monitor` makes the slug from the task's name, in lowercase with dashes, and `sentry_monitor_as` sets it. Tasks you don't mark don't check in, since each monitor counts against your Sentry plan, and neither does a run that is skipped.

`sentry_monitor` marks each run with a `when` predicate that is always `true`. The `sentry` crate has no check-in API, so the crate sends `MonitorCheckIn` envelope items itself.

## Traces over OTLP

This crate doesn't trace: Laravel already [exports traces over OTLP](https://laravel.com/rust/docs/tracing), and Sentry accepts them. Turn on `laravel-rust`'s `opentelemetry` feature, then copy the OTLP endpoint and public key from **Client Keys (DSN)** into `.env`:

```ini
OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=https://o0.ingest.sentry.io/api/0/integration/otlp/v1/traces
OTEL_EXPORTER_OTLP_TRACES_HEADERS="x-sentry-auth=sentry sentry_key=examplePublicKey"
OTEL_TRACES_SAMPLER=parentbased_traceidratio
OTEL_TRACES_SAMPLER_ARG=0.1
```

Sample traces with `OTEL_TRACES_SAMPLER`, not `SENTRY_TRACES_SAMPLE_RATE`.

With this crate's `opentelemetry` feature, every event, including those you capture with the `sentry` crate, carries the trace and span ID of the span it happened in, so Sentry shows the error on its trace. Without the feature they aren't linked: the `sentry` crate gives each event a trace ID of its own, which no exported trace has. An event whose trace the sampler dropped keeps its trace ID, with no trace to show.

## Testing

Run `sentry:test` after deploying. It sends a test event, waits for it to leave, and prints its event ID:

```shell
laravel sentry:test
```

Your tests read `.env`. If it holds a DSN, keep tests from reporting by adding these overrides to `with_envs` in `src/testing.rs`. `null` counts as no value, and the second variable is read when the first has none:

```rust
("SENTRY_LARAVEL_DSN", "null"),
("SENTRY_DSN", "null"),
```

To check what your application reports, give the client the `sentry` crate's test transport, with its `test` feature, and any DSN. Sentry's own test DSN is on a domain that never resolves:

```rust
use std::sync::Arc;

use laravel::testing::prelude::*;
use laravel_sentry::SentryConfig;
use sentry::test::TestTransport;

#[laravel::test]
async fn a_declined_card_is_reported() {
    let transport = TestTransport::new();
    let app = app::testing::configure()
        .with_env("SENTRY_LARAVEL_DSN", "https://public@sentry.invalid/1")
        .with_config({
            let transport = Arc::clone(&transport);
            move |config, _| {
                config.section_mut::<SentryConfig>().transport = Some(Arc::new(transport));
            }
        })
        .create();

    app.post("/checkout").await.assert_server_error();

    let events = transport.fetch_and_clear_events();
    assert_eq!(events.len(), 1);
}
```

A test's application doesn't install its logging, so jobs share the test's scope and log lines aren't breadcrumbs. Install the layer on the test's thread for those:

```rust
use tracing_subscriber::layer::SubscriberExt;

let _logging = tracing::subscriber::set_default(
    tracing_subscriber::registry().with(laravel_sentry::layer()),
);
```

This crate's own tests do the same: `tests/app.rs` covers requests, personal data and credentials, ignored errors, Crons, `sentry:test` and an application without a DSN, `tests/logging.rs` covers failed jobs and breadcrumbs, and `tests/panics.rs` covers the panic hook. Nothing in them reaches the network.

`examples/sentry-demo` is a small app with this README's setup code in it, and CI builds it. Its home page makes it report each case above, and [docs/manual-test.md](docs/manual-test.md) walks through watching them arrive in a real Sentry project.

## License

MIT. See [LICENSE](LICENSE).
