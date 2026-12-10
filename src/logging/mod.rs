//! The logging layer that gives work its own scope, and the breadcrumbs of log lines and queries.

pub(crate) mod layer;
#[cfg(feature = "database")]
pub(crate) mod queries;
