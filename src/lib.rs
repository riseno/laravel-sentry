//! Sentry error reporting for Laravel Rust.
//!
//! [`SentryServiceProvider`] starts the `sentry` client from [`SentryConfig`] and reports what
//! Laravel's error handler reports: server errors, panics, failed jobs and failed scheduled tasks.
//! [`capture_request`] gives each request's events the request and the signed-in user, and the
//! logging [`layer`] gives every job, scheduled task and command a scope of its own, with log lines
//! as breadcrumbs. Tasks marked with [`SentryMonitor`] check in with Sentry Crons, and
//! [`report_uncaught_panics`] reports the panics Laravel doesn't catch. `sentry:test` sends a test
//! event. Traces stay with Laravel's OTLP exporter, which Sentry accepts.

mod config;
mod console;
mod errors;
mod http;
mod logging;
mod provider;
#[cfg(feature = "opentelemetry")]
mod traces;

pub use config::SentryConfig;
pub use console::crons::SentryMonitor;
pub use errors::panics::report_uncaught_panics;
pub use http::request::capture_request;
pub use logging::layer::layer;
pub use provider::SentryServiceProvider;

/// A JSON value as Sentry shows it in a tag or an ID: a string without its quotes.
fn text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}
