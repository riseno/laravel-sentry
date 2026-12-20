# Changelog

## 0.3.0

- Supports `laravel-rust` 0.4.0, which it now requires. For `laravel-rust` 0.3, stay on 0.2.
- No changes to the crate's API: 0.4.0's breaking changes don't touch it.
- An error's event now has the stack frames from `Error::frames` when Laravel captured them (`APP_DEBUG=true`, or `Errors::capture_backtraces(true)`), so a release build can send a stack trace without `RUST_BACKTRACE`. Without frames it has the place where the error became a Laravel error, as before (with the file path trimmed the way Laravel does). `RUST_BACKTRACE=1` still wins.
- Added the packages.atomesh.io page as the crate's homepage on crates.io.

## 0.2.1

- Reorganized the source into folders and rewrote the README; no API changes.

## 0.2.0

- Supports `laravel-rust` 0.3.0, which it now requires. For `laravel-rust` 0.2, stay on 0.1.
- No changes to the crate's API: 0.3.0's breaking changes (the database drivers, CSRF's `403`, fallbacks) don't touch it. With the `database` feature, query breadcrumbs come from `db::listen` on the new drivers as before, with the SQL and never its bound values. A CSRF failure is now a `403`, which isn't reported, as the `419` wasn't.
- `SentryConfig::user_from` is still how events get the user: 0.3.0 doesn't make `laravel::auth::user_id` public either.

## 0.1.0

- First release: Sentry reporting for server errors, panics, failed jobs and scheduled tasks, with the request, the signed-in user, log and query breadcrumbs, Crons check-ins, trace linking over OTLP and a `sentry:test` command.
