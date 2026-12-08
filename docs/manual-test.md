# Reporting to a real Sentry project

CI replaces Sentry with a test transport, so it can't show that Sentry takes the crate's events and check-ins, or how it groups them. This run does, with the example app in `examples/sentry-demo`, whose home page makes it report each case. The app only sends to Sentry, so it needs no tunnel or public hostname.

## 1. Sentry project

In Sentry, create a project for the platform **Rust**, or use one you have. Open its **Settings → Client Keys (DSN)** and note:

- the **DSN**, such as `https://examplePublicKey@o0.ingest.us.sentry.io/0`
- the **OTLP Traces Endpoint**, such as `https://o0.ingest.us.sentry.io/api/0/integration/otlp/v1/traces`
- the **public key**, the part of the DSN between `https://` and `@`, which the page also lists on its own

The DSN is enough for errors and Crons. The OTLP values are only for linking errors to their traces.

## 2. Fill in `.env`

From the repository:

```sh
cd examples/sentry-demo
cargo run --example sentry-demo --features database,opentelemetry -- key:generate
```

That creates `examples/sentry-demo/.env` from `.env.example`, with a new `APP_KEY`. If `.env` exists already, it only sets the key. Git ignores `.env`, so keep it to yourself with `chmod 600 .env`, and fill it in:

```ini
SENTRY_DSN=https://examplePublicKey@o0.ingest.us.sentry.io/0
SENTRY_SEND_DEFAULT_PII=false
SENTRY_RELEASE=4f9c2e1
OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=https://o0.ingest.us.sentry.io/api/0/integration/otlp/v1/traces
OTEL_EXPORTER_OTLP_TRACES_HEADERS="x-sentry-auth=sentry sentry_key=examplePublicKey"
```

`SENTRY_RELEASE` is optional. `git rev-parse --short HEAD` prints a good one. Leave the two `OTEL_*` values blank to send errors without traces. Then create the SQLite database, with its tables and the demo user:

```sh
cargo run --example sentry-demo --features database,opentelemetry -- migrate --seed
```

## 3. Start the app

Laravel Rust 0.2.0 can't run the queue worker or the scheduler inside the server's process, so the app runs as three processes. Start each in a terminal of its own, in `examples/sentry-demo`:

```sh
cargo run --example sentry-demo --features database,opentelemetry
cargo run --example sentry-demo --features database,opentelemetry -- queue:work
cargo run --example sentry-demo --features database,opentelemetry -- schedule:work
```

The first serves the app at `http://127.0.0.1:8000`, the second runs the queued job, and the third runs the scheduled tasks at the start of each minute. Each reads `.env` as it starts, so restart all three after you change it. Stop them with Ctrl+C.

## 4. Checklist

Open `http://127.0.0.1:8000`. Its links and buttons are the cases below, each with what Sentry should show. Sentry's **Issues** page groups the events, and an issue's **Events** tab lists each one. An issue's title is the error's full type and message, such as `sentry_demo::handlers::scenarios::CardDeclined: The card was declined`, which the table shortens to the type's last part. To read everything an event carries, open it and choose **View JSON**.

Before the first case, press **Log in as the demo user**, so the errors after it carry the user.

| Case | What to do | What Sentry shows | ☐ |
| --- | --- | --- | --- |
| Server error | Open **Server error** (`/error`) | An `error` issue, `CardDeclined: The card was declined`. The event has the request (`GET http://127.0.0.1:8000/error` and its headers, without `Cookie`), the transaction `GET /error`, the tags `route`, `request_id`, `environment` (`local`) and `release` if you set one, and the user with the ID `1` and nothing else | ☐ |
| No credentials | Run the curl command below | A new `CardDeclined` event, transaction `GET /api/error`, whose request headers are `accept`, `host` and `user-agent`. Its JSON has no `secret-` anywhere | ☐ |
| Expected outcomes | Open **Not found** (`/missing`) and **failed validation** (`/api/invalid`) | Nothing. The server's log shows `GET 404 /missing` and `GET 422 /api/invalid` | ☐ |
| Panic in a handler | Open **Panic in a handler** (`/panic`) | One `fatal` event per click, `panic: the disk is full`, unhandled, at its line in `examples/sentry-demo/main.rs`, with the request and the user | ☐ |
| Panic in a thread | Open **Panic in a thread of its own** (`/thread-panic`) | One `fatal` event per click, `panic: the report thread gave up`, at its line in `main.rs`, with no request or user. The server's log prints the panic | ☐ |
| Failed job | Press **Queue a job that always fails** | The worker logs `retrying` twice and `failed` once. Sentry gets one `error` event, `WarehouseDown: The warehouse API is down`, with the transaction `sentry_demo::jobs::SyncStock`, the tags `job`, `job.id`, `job.queue` (`default`), `job.connection` (`database`) and `job.attempt` (`3`), and the breadcrumb `Syncing the stock with the warehouse`. No event for attempts 1 or 2 | ☐ |
| Crons | Wait for the start of a minute, with `schedule:work` running | On the **Crons** page, the monitor `reports-send` with an `ok` check-in, and `prune-users` with an `error` check-in, each on the schedule `* * * * *` in UTC, one check-in a minute. Each `prune-users` run also reports `UsersLocked: The users table is locked`, which Sentry groups into one issue. Sentry may open an issue of its own for the monitor's failures too | ☐ |
| Breadcrumbs | Open **Breadcrumbs** (`/breadcrumbs`) | An `error` issue, `NoCustomer: The order has no customer`, whose breadcrumbs are the log line `Looking up the order's customer` with `order: 1042`, then the query `SELECT COUNT(*) FROM users WHERE email = ?` with its connection and duration. Its JSON has no `hidden@example.com` | ☐ |
| Traces | With the `OTEL_*` values set, open **Server error** again | The event's **Trace** section shows the request's trace, whose root span is `GET /error` | ☐ |
| `sentry:test` | Run `cargo run --example sentry-demo --features database,opentelemetry -- sentry:test` | It prints `Sent the test event <event ID> to Sentry.`, and the issue `This is a test event from laravel-sentry.` has an event with that ID | ☐ |

The curl command for the credentials check sends three credentials to a route of the `api` group, which passes the `Cookie` header on as it was sent:

```sh
curl -i http://127.0.0.1:8000/api/error \
  -H 'Authorization: Bearer secret-bearer' \
  -H 'Cookie: laravel_session=secret-session' \
  -H 'X-Api-Key: secret-key'
```

### With personal data on

Set `SENTRY_SEND_DEFAULT_PII=true` in `.env`, restart the server, and repeat two cases, logged in as the demo user:

| Case | What Sentry shows | ☐ |
| --- | --- | --- |
| Server error | The user has the ID `1`, the email `demo@example.com`, the username `Demo User` and the IP address `127.0.0.1` | ☐ |
| No credentials | The user is only the IP address, since curl isn't logged in, and the JSON still has no `secret-` | ☐ |

Set it back to `false` afterwards.

### When a step fails

| What you see | What it means |
| --- | --- |
| `Sentry is off: set SENTRY_LARAVEL_DSN or SENTRY_DSN` when a process starts | `.env` has no DSN, or the process started before you saved it. |
| The app doesn't start, and the error names `SENTRY_DSN` | The DSN doesn't parse. Copy it again from **Client Keys (DSN)**. |
| `sentry:test` says the event couldn't be sent within 10 seconds | This machine can't reach Sentry's ingest host. |
| **Log in as the demo user** answers `404` | The database has no demo user. Run `migrate --seed`. |
| A button answers `419` | The page's form token is out of date, as after a login or a restart. Reload the page. |
| The worker never runs the job, or no check-ins arrive | `queue:work` or `schedule:work` isn't running, or reads another `.env`: start it in `examples/sentry-demo`. |
| A monitor never appears under **Crons** | Each monitor counts against your plan. Check that it has room for two. |
| The event has a trace ID but no trace to show | The `OTEL_*` values are blank or wrong. The server logs the export's errors. |
