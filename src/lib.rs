//! Sentry error reporting for Laravel Rust.
//!
//! [`SentryServiceProvider`] starts the `sentry` client from [`SentryConfig`] and reports what
//! Laravel's error handler reports: server errors, panics, failed jobs and failed scheduled tasks.
//! [`capture_request`] gives each request's events the request and the signed-in user, and the
//! logging [`layer`] gives every job, scheduled task and command a scope of its own, with log lines
//! as breadcrumbs. Tasks marked with [`SentryMonitor`] check in with Sentry Crons, and
//! [`report_uncaught_panics`] reports the panics Laravel doesn't catch. `sentry:test` sends a test
//! event. Traces stay with Laravel's OTLP exporter, which Sentry accepts.

mod command;
mod config;
mod crons;
mod layer;
mod panics;
mod provider;
#[cfg(feature = "database")]
mod queries;
mod report;
mod request;
#[cfg(feature = "opentelemetry")]
mod traces;
mod user;

pub use config::SentryConfig;
pub use crons::SentryMonitor;
pub use layer::layer;
pub use panics::report_uncaught_panics;
pub use provider::SentryServiceProvider;
pub use request::capture_request;

/// A JSON value as Sentry shows it in a tag or an ID: a string without its quotes.
fn text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}
