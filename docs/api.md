# laravel-sentry reference

Every public item is at the crate root, as `laravel_sentry::Name`. The [README](../README.md) shows how to use them, and [docs.rs](https://docs.rs/laravel-sentry) has the full documentation.

- [Items](#items)
- [Configuration](#configuration)
- [Features](#features)
- [What is reported](#what-is-reported)
- [Scopes and tags](#scopes-and-tags)
- [Breadcrumbs](#breadcrumbs)
- [Personal data](#personal-data)
- [Crons check-ins](#crons-check-ins)
- [The `sentry:test` command](#the-sentrytest-command)

## Items

| Item | What it does |
| --- | --- |
| `SentryServiceProvider` | In `register`: starts the client from `SentryConfig`, reports what the error handler reports with `report_all`, appends `capture_request` to the `web` and `api` groups, adds `layer()` to the logging, and sends the Crons check-ins. With `sanctum`, listens for Sanctum's `TokenAuthenticated` at dispatch. In `boot`, with a DSN and `database`: records the queries. Without a DSN it only adds `sentry:test`, and logs a warning at boot |
| `SentryConfig` | The configuration section. Its fields are under [Configuration](#configuration) |
| `SentryConfig::user_from::<U>(map: impl Fn(&U) -> sentry::User)` | Puts the signed-in `U: Authenticatable` on each request's events. The ID is `auth_id` unless `map` sets one |
| `SentryMonitor` | Implemented for `laravel::schedule::Task`. `sentry_monitor()` checks the task in under a slug made from its name, and `sentry_monitor_as(slug)` under `slug` |
| `capture_request` | Middleware that gives a request its own scope, as under [Scopes and tags](#scopes-and-tags). For routes outside `web` and `api`. With `sanctum`, its events carry the ID of the user a Sanctum token authenticated, wherever the guard is in the middleware |
| `layer()` | The `tracing` layer that gives each job, scheduled task, command and tick its own scope, and turns log lines into breadcrumbs. For a subscriber of your own, as in a test |
| `report_uncaught_panics()` | Installs a panic hook that reports, as a `fatal` event, each panic Laravel doesn't catch. Call it first in `main`. A second call does nothing |

## Configuration

`SentryConfig` reads these. Set its fields in `with_config` to override the environment.

| Env var | Field | Default | What it sets |
| --- | --- | --- | --- |
| `SENTRY_LARAVEL_DSN`, then `SENTRY_DSN` | `dsn` | none | The project's DSN. Without one, nothing is sent. `null` counts as none |
| `APP_ENV` | | `production` | The environment of every event and check-in |
| `SENTRY_RELEASE` | `release` | none | The release events are filed under, such as a git SHA |
| `SENTRY_SAMPLE_RATE` | `sample_rate` | `1` | The share of error events that is sent, from 0 to 1 |
| `SENTRY_TRACES_SAMPLE_RATE` | `traces_sample_rate` | `0` | The share of transactions started with the `sentry` crate that is sent. This crate starts none |
| `SENTRY_SEND_DEFAULT_PII` | `send_default_pii` | `false` | Whether events may carry [personal data](#personal-data) |
| | `transport` | Sentry's API | Where events go instead, such as a `sentry::test::TestTransport` |
| | `user_from(..)` | none | How to find the [signed-in user](#items) |

A DSN or sample rate that doesn't parse stops the application from starting. When the application exits, the client sends what is still waiting, for up to two seconds.

## Features

None is on by default.

| Feature | What it adds |
| --- | --- |
| `database` | Query breadcrumbs, from `db::listen`. It turns on `laravel-rust`'s `database`, which needs one of its driver features, such as `database-postgres` |
| `opentelemetry` | The trace and span ID of the current OpenTelemetry span on every event, so Sentry shows the event on the trace Laravel exports. It turns on `laravel-rust`'s `opentelemetry` |
| `sanctum` | The user ID on the events of a request that a [laravel-sanctum](https://crates.io/crates/laravel-sanctum) 0.6 token authenticates, from the token's `tokenable_id`, without `user_from`. The token must be Sanctum's `PersonalAccessToken`, not a model of your own. It adds laravel-sanctum, which turns on `laravel-rust`'s `database`, so it needs a driver feature too |

## What is reported

Everything Laravel's error handler reports. It doesn't report expected outcomes, such as a `404` or failed validation, or the types ignored with `errors.dont_report::<T>()`.

| Source | Level | What the event has |
| --- | --- | --- |
| An error that fails a request with a `5xx` | `error` | The error's type and message, its causes, innermost first, and the place it became a Laravel error, or the backtrace with `RUST_BACKTRACE=1`, or the stack frames Laravel captured (`APP_DEBUG=true` or `Errors::capture_backtraces(true)`). The request's scope |
| A panic that Laravel catches, in a handler, job or scheduled task | `fatal` | An exception of type `panic`, unhandled, with the panic's message and place |
| A queued job that fails for good | `error` | The job's scope. Attempts that will be retried aren't reported |
| A scheduled task, command or tick that fails | `error` | Its scope |
| An error passed to `laravel::report` | `error` | The scope it was reported in |
| A panic Laravel doesn't catch, with `report_uncaught_panics` | `fatal` | As a caught panic. The hook waits for the event to be sent |

Lines logged at `error` are breadcrumbs, not events.

## Scopes and tags

Each request, job, scheduled task, command and tick runs in a scope of its own, so its events carry only its own tags and breadcrumbs.

| Scope | Transaction | Tags | Also |
| --- | --- | --- | --- |
| Request, from `capture_request` | The method and route pattern, `GET /orders/{order}`, or the path without a route | `route` (the route's handler), `request_id` (from `X-Request-Id`) | The method, the URL without its query string, the headers without credentials, and the user. Never the body |
| Job | The job's name | `job`, `job.id`, `job.queue`, `job.connection`, `job.attempt` | A `job` context with the same fields |
| Scheduled task | The task's description | `scheduled_task` | A `scheduled_task` context |
| Command | The command's name | `command` | A `command` context |
| Tick | The tick's label | `tick` | A `tick` context |

Every event also has the environment, and the release when one is set.

## Breadcrumbs

| Breadcrumb | Type and category | What it has |
| --- | --- | --- |
| A line logged at `info` and above | `log`, the line's target | The message, the level and the fields. Laravel's own line for a reported error is left out, since it is the event |
| A query, with `database` | `query`, `db.sql.query` | The SQL as sent, with placeholders and never the bound values, and `connection` and `duration_ms` |

The log lines and queries of Laravel's own bookkeeping, such as a worker reserving and deleting jobs, are left out.

## Personal data

| | Without `SENTRY_SEND_DEFAULT_PII` | With it |
| --- | --- | --- |
| The user | The ID | The ID, the email and username from `user_from`, and the IP address. A guest is their IP address. A Sanctum token's user is the ID and the IP address |
| Address headers: `Forwarded`, `X-Forwarded-For`, `X-Real-IP`, `X-Client-IP`, `CF-Connecting-IP`, `True-Client-IP`, `Fastly-Client-IP` | Left out | Sent |
| Credentials: `Cookie`, `Set-Cookie`, headers whose name contains `auth`, `token`, `secret`, `password`, `session`, `signature`, `csrf` or `xsrf`, and headers whose name ends in `key` | Left out | Left out |
| The query string and the body | Left out | Left out |

Breadcrumbs carry log lines as they were written, with their fields.

## Crons check-ins

| | |
| --- | --- |
| Statuses | `in_progress` as a run starts, then `ok` or `error` when it finishes, with its duration in seconds |
| Slug | From `sentry_monitor`: the task's name in lowercase letters and digits, with a dash for each run of anything else, at most 50 characters. `sentry_monitor_as` sets it |
| Monitor | Created by the first check-in, with the task's cron expression in UTC, as the scheduler reads it |
| Environment | The client's, from `APP_ENV` |
| Not checked in | Tasks without `sentry_monitor`, and skipped runs |

`sentry_monitor` adds a `when` predicate that is always `true` to the task, and the check-ins are sent as `MonitorCheckIn` envelope items, since the `sentry` crate has no check-in API.

## The `sentry:test` command

`sentry:test` sends the event `This is a test event from laravel-sentry.`, waits up to 10 seconds for it to be sent, and prints `Sent the test event <event ID> to Sentry.` It exits with `1` when the application has no DSN, when the sample rate dropped the event, or when the event wasn't sent in time.
