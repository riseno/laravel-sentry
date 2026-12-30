# Changelog

## 0.5.0

Released on 2026-12-30.

- Supports `laravel-rust` 0.7.0, which it now requires. For `laravel-rust` 0.5, stay on 0.4.
- The `sanctum` feature now requires laravel-sanctum 0.7. Laravel Rust's `Authenticatable` has a `token_can` of its own, so check abilities with `HasApiTokens::token_can(&user, ..)`.
- No other changes to the crate's API: 0.6.0's and 0.7.0's breaking changes don't touch it.

## 0.4.0

Released on 2026-12-27.

- Supports `laravel-rust` 0.5.0, which it now requires. For `laravel-rust` 0.4, stay on 0.3.
- The `sanctum` feature now requires laravel-sanctum 0.6, whose `HasApiTokens` needs a `type Token`. Set it to `PersonalAccessToken` to keep your users' IDs on events: the crate listens for Sanctum's `TokenAuthenticated` of that model only, so a token model of your own puts no user on events.
- No other changes to the crate's API: 0.5.0's breaking changes don't touch it.

## 0.3.1

Released on 2026-12-21.

- New `sanctum` feature: the events of a request that a laravel-sanctum 0.4 token authenticates now carry the user's ID, where they had no user. Sanctum's guard runs in route middleware, after `capture_request` has looked the user up, so the crate listens for Sanctum's `TokenAuthenticated` (at dispatch, so a transaction around the request doesn't hold it back), and the request's events read the ID as they are captured, wherever the guard is in the middleware.
- Only the ID, by default: Sanctum's event carries the token, not the user, so `user_from`'s email and username aren't added for these requests. With `SENTRY_SEND_DEFAULT_PII` the IP address is, as for any request. Other `Authenticate::via` guards still put no user on events.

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
