use std::collections::BTreeMap;

use laravel::db::QueryInfo;
use sentry::{Breadcrumb, Hub};

/// Adds a query to the current scope's breadcrumbs: its SQL as sent, with placeholders, and never
/// the values bound to it. Laravel's own bookkeeping queries are left out.
pub(crate) fn record(query: &QueryInfo) {
    if crate::logging::layer::in_bookkeeping() {
        return;
    }
    let data = BTreeMap::from([
        ("connection".to_owned(), query.connection.clone().into()),
        (
            "duration_ms".to_owned(),
            (query.elapsed.as_secs_f64() * 1000.0).into(),
        ),
    ]);

    Hub::current().add_breadcrumb(Breadcrumb {
        ty: "query".to_owned(),
        category: Some("db.sql.query".to_owned()),
        message: Some(query.sql.clone()),
        data,
        ..Breadcrumb::default()
    });
}
