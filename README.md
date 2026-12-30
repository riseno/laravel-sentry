# laravel-sentry

[Sentry](https://sentry.io) error reporting for [Laravel Rust](https://laravel.com/rust), the counterpart of [sentry/sentry-laravel](https://github.com/getsentry/sentry-laravel) for PHP.

## Why

The [logging guide](https://laravel.com/rust/docs/logging#sentry) wires the `sentry` crate in by hand. This crate does it in one service provider, and adds the request, the signed-in user, failed jobs, breadcrumbs, Crons check-ins and a `sentry:test` command.

## Requirements

Rust 1.99 or newer and `laravel-rust` 0.7.0. The previous minor is for `laravel-rust` 0.5: use `laravel-sentry = "0.4"`. For 0.4, use `"0.3"`; for 0.3, use `"0.2"`; for 0.2, use `"0.1"`.

## Install

```toml
laravel-sentry = "0.5"
```

## At a glance

```rust
// src/main.rs, first thing: report the panics Laravel doesn't catch.
laravel_sentry::report_uncaught_panics();

// src/app.rs: start Sentry, and report errors, panics, failed jobs and failed tasks.
providers.add(laravel_sentry::SentryServiceProvider);

// with_config: the signed-in user on each request's events.
config.section_mut::<SentryConfig>().user_from(|user: &User| sentry::User {
    email: Some(user.email.clone()), // sent only with SENTRY_SEND_DEFAULT_PII=true
    ..Default::default()
});

// with_schedule: check tasks in with Sentry Crons.
schedule.command("reports:send").daily().sentry_monitor();
schedule.call(prune_users).hourly().sentry_monitor_as("prune-users");

// A route outside the web and api groups.
route.post("/hooks/stripe", hook).middleware(laravel_sentry::capture_request);

// Report an error yourself, as the error handler does.
laravel::report(error);
```

```shell
laravel sentry:test   # with SENTRY_LARAVEL_DSN in .env: sends a test event and prints its ID
```

Every setting, feature, tag and breadcrumb is in [docs/api.md](docs/api.md), and every item on [docs.rs](https://docs.rs/laravel-sentry).

## Contents

- [Setting up](#setting-up)
- [What is reported](#what-is-reported)
- [Adding the signed-in user](#adding-the-signed-in-user)
- [Capturing requests](#capturing-requests)
- [Keeping personal data out](#keeping-personal-data-out)
- [Reading breadcrumbs](#reading-breadcrumbs)
- [Monitoring scheduled tasks](#monitoring-scheduled-tasks)
- [Linking errors to traces](#linking-errors-to-traces)
- [Testing your app](#testing-your-app)
- [Limits](#limits)
- [Testing the crate](#testing-the-crate)

## Setting up

Register the provider in `src/app.rs`, and put your project's DSN in `.env`.

```rust
.with_providers(|providers| {
    providers.add(laravel_sentry::SentryServiceProvider);
})
```

```ini
# Your Sentry project → Settings → Client Keys (DSN)
SENTRY_LARAVEL_DSN=https://examplePublicKey@o0.ingest.sentry.io/0
SENTRY_RELEASE=4f9c2e1
```

To report the panics Laravel doesn't catch too, such as one in a thread you spawn, install the hook first thing in `src/main.rs`:

```rust
fn main() -> ExitCode {
    laravel_sentry::report_uncaught_panics();

    app::configure().run()
}
```

- Turn on `database` for query breadcrumbs if the app has a database, `opentelemetry` to [link errors to traces](#linking-errors-to-traces), and `sanctum` if [laravel-sanctum](https://crates.io/crates/laravel-sanctum) tokens sign users in: `laravel-sentry = { version = "0.5", features = ["database", "opentelemetry", "sanctum"] }`.
- Run `laravel sentry:test` after deploying. It sends a test event, waits for it to leave, and prints its event ID.
- `APP_ENV` is the environment. The sample rates and the other variables are in [the configuration table](docs/api.md#configuration). A DSN or rate that doesn't parse stops the app from starting.
- `SentryConfig` is a [configuration section](https://laravel.com/rust/docs/configuration), so `with_config` can change any of it. [The user](#adding-the-signed-in-user) and `transport` can only be set there.
- Without a DSN, the provider only adds `sentry:test`, and logs one warning at boot.
- The container keeps the client while the process runs. When the app exits, it sends what is still waiting, for up to two seconds.

## What is reported

Whatever Laravel's [error handler](https://laravel.com/rust/docs/errors) reports reaches Sentry, through the reporter the provider registers with `report_all`.

| What happens | What Sentry gets |
| --- | --- |
| A request fails with a `5xx` | An `error` event with the request and the user |
| A handler, job or scheduled task panics | A `fatal` event with the panic's message and place |
| A queued job fails for good | An `error` event tagged with the job, its queue, connection and attempt. Attempts that will be retried aren't reported |
| A scheduled task, command or tick fails | An `error` event tagged with what failed |
| You pass an error to `laravel::report` | An `error` event |
| A thread you spawn panics | A `fatal` event, with `report_uncaught_panics` |

- Expected outcomes, such as a `404` or failed validation, aren't reported, because Laravel doesn't report them. Neither are the types you ignore with `errors.dont_report::<T>()`.
- An event has the error's message, its causes, and the place where it became a Laravel error, or its whole backtrace with `RUST_BACKTRACE=1`. With `APP_DEBUG=true`, or `Errors::capture_backtraces(true)`, it has the stack frames Laravel captured for the `5xx` errors and panics instead.
- Lines you log at `error` are breadcrumbs, not events. To report an error, pass it to `laravel::report`.
- Each panic is reported once. Laravel installs its panic hook on top of this crate's as the app starts, and passes on only the panics it isn't about to catch. That is why `report_uncaught_panics` runs before `Application::configure()`, and why the `sentry` crate's own panic integration stays off.

## Adding the signed-in user

Tell the crate your user type, and each request's events carry the signed-in user's ID.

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

- The ID is the user's `auth_id` unless the closure sets one. The email and username are only sent with [personal data](#keeping-personal-data-out) on.
- The user is looked up as `request.user::<User>()` looks them up, once per request, and a handler that loads the user shares the lookup.
- With the `sanctum` feature, a request that a laravel-sanctum token authenticates carries the token's user ID, even without `user_from`, whichever middleware runs first. Sanctum's guard runs in route middleware, after the lookup, so the ID comes from Sanctum's `TokenAuthenticated` event, as in sentry-laravel. The event has the token, not the user, so `user_from`'s email and username aren't added for these requests. Only Sanctum's own `PersonalAccessToken` is listened for: a user with a [token model of your own](https://crates.io/crates/laravel-sanctum) isn't added.

## Capturing requests

The `capture_request` middleware gives each request a Sentry scope of its own, and the provider adds it to the `web` and `api` groups, where the route and the session are known.

Add it to a route outside the groups yourself: `route.post("/hooks/stripe", hook).middleware(laravel_sentry::capture_request)`.

- Its events carry the method, the URL without the query string, the route's pattern as the transaction (`GET /orders/{order}`), the `route` and `request_id` tags, the headers and the signed-in user. [Every field](docs/api.md#scopes-and-tags).
- The body is never sent, and neither are [credentials](#keeping-personal-data-out).

## Keeping personal data out

Credentials are never sent, and `SENTRY_SEND_DEFAULT_PII` decides the rest.

```ini
SENTRY_SEND_DEFAULT_PII=true
```

- Never sent, whatever it says: cookies, headers whose name contains a word such as `auth`, `token`, `secret` or `csrf`, headers whose name ends in `key`, the query string and the body. [The full rules](docs/api.md#personal-data).
- Off, the default: an event's user is only their ID, and the headers that carry the client's address, such as `X-Forwarded-For`, are left out.
- On: the user also has the email and username your closure gives and the client's IP address, and those headers are sent.
- Breadcrumbs carry your log lines as you wrote them, so keep secrets out of log messages and fields.

## Reading breadcrumbs

An event carries the breadcrumbs of the work it happened in: its log lines and, with the `database` feature, its queries.

```rust
let email = "hidden@example.com";
tracing::info!(order = 1042, "Looking up the order's customer");
db::query!("SELECT COUNT(*) FROM users WHERE email = {email}")
    .scalar::<i64>()
    .await?;
```

An error after these has two breadcrumbs: the line with its `order` field, and the query with its placeholder, its connection and its duration, never `hidden@example.com`.

- The provider adds `laravel_sentry::layer()` to the app's logging. Each job, scheduled task, command and tick runs in a Sentry scope of its own, as each request does, tagged with what it is. [The tags](docs/api.md#scopes-and-tags).
- Lines at `info` and above are breadcrumbs. Laravel's own line for a reported error is the event, so it isn't a breadcrumb too.
- Laravel's bookkeeping queries, such as a worker reserving jobs, are left out.

## Monitoring scheduled tasks

A task you mark with `sentry_monitor` checks in with [Sentry Crons](https://docs.sentry.io/product/crons/), as `->sentryMonitor()` does in PHP.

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

- Each run checks in `in_progress` as it starts, then `ok` or `error` with its duration. The first check-in creates the monitor, with the task's cron expression in UTC.
- `sentry_monitor` makes the slug from the task's name, in lowercase with dashes. `sentry_monitor_as` sets it.
- Tasks you don't mark don't check in, since each monitor counts against your Sentry plan, and neither does a skipped run.

## Linking errors to traces

Laravel already [exports traces over OTLP](https://laravel.com/rust/docs/tracing), which Sentry accepts, and the `opentelemetry` feature puts each event on its trace.

```ini
# Client Keys (DSN) → OTLP Traces Endpoint, and the DSN's public key
OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=https://o0.ingest.sentry.io/api/0/integration/otlp/v1/traces
OTEL_EXPORTER_OTLP_TRACES_HEADERS="x-sentry-auth=sentry sentry_key=examplePublicKey"
OTEL_TRACES_SAMPLER=parentbased_traceidratio
OTEL_TRACES_SAMPLER_ARG=0.1
```

- The feature turns on `laravel-rust`'s `opentelemetry`, which exports the traces.
- Every event, including those you capture with the `sentry` crate, carries the trace and span ID of the span it happened in. Without the feature, each event has a trace ID of its own, which no exported trace has.
- Sample traces with `OTEL_TRACES_SAMPLER`. `SENTRY_TRACES_SAMPLE_RATE` only samples the transactions you start with the `sentry` crate.
- An event whose trace the sampler dropped keeps its trace ID, with no trace to show.

## Testing your app

Keep your tests from reporting, or give the client a test transport and check what your app reports.

Your tests read `.env`. If it holds a DSN, add these overrides to `with_envs` in `src/testing.rs`. `null` counts as no value, and the second variable is read when the first has none:

```rust
("SENTRY_LARAVEL_DSN", "null"),
("SENTRY_DSN", "null"),
```

To check what is reported, give the client the `sentry` crate's test transport, with its `test` feature, and any DSN. Sentry's own test DSN is on a domain that never resolves:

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

A test's app doesn't install its logging, so jobs share the test's scope and log lines aren't breadcrumbs. Install the layer on the test's thread for those:

```rust
use tracing_subscriber::layer::SubscriberExt;

let _logging = tracing::subscriber::set_default(
    tracing_subscriber::registry().with(laravel_sentry::layer()),
);
```

## Limits

- Routes that sign the user in only with their own guard, `Authenticate::via`, don't put the user on events. The guard runs after the group middleware and fires no event, so the user is only known from the session. laravel-sanctum's guard is the exception, with the `sanctum` feature: its tokens put the user's ID on events.
- `laravel-rust` doesn't make `auth::user_id` public, so the user needs `user_from` and your user type.
- Panics Laravel doesn't catch are only reported when `report_uncaught_panics()` runs first in `main`. A panic before the app has started Sentry isn't sent anywhere.
- The crate starts no Sentry transactions. Performance data goes over Laravel's OTLP export.

## Testing the crate

`tests/app.rs` covers requests, personal data and credentials, ignored errors, Crons, `sentry:test` and an app without a DSN. `tests/logging.rs` covers failed jobs and breadcrumbs, `tests/panics.rs` the panic hook, and `tests/sanctum.rs` (`--features sanctum`) the users of Sanctum tokens and the session. Nothing in them reaches the network.

`examples/sentry-demo` is a small app with this README's setup code in it, which `tests/readme.rs` checks and CI builds. Its home page makes it report each case above, and [docs/manual-test.md](docs/manual-test.md) walks through watching them arrive in a real Sentry project.

## License

MIT. See [LICENSE](LICENSE).
