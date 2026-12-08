use std::cell::{Cell, RefCell};
use std::sync::Arc;

use sentry::integrations::tracing::BreadcrumbLayer;
use sentry::protocol::Context as SentryContext;
use sentry::{Hub, HubSwitchGuard};
use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{LevelFilter, filter_fn};
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::text;

/// The spans Laravel runs work outside a request in: their target, their name, and the field
/// that names the work.
const WORK: [(&str, &str, &str); 4] = [
    ("laravel::queue", "job", "job"),
    ("laravel::schedule", "scheduled_task", "task"),
    ("laravel::console", "command", "command"),
    ("laravel::tick", "tick", "tick"),
];

/// The span of Laravel's own bookkeeping, such as a queue worker reserving and deleting jobs.
const UNTRACED: &str = "laravel::untraced";

/// The `tracing` layer that gives each job, scheduled task, command and tick a Sentry scope of its
/// own, tagged with what it is, and turns log lines at `info` and above into breadcrumbs.
///
/// [`SentryServiceProvider`](crate::SentryServiceProvider) adds it to the application's logging.
/// Add it yourself where that logging isn't installed, as in a test, or in a process with a
/// subscriber of its own:
///
/// ```
/// use tracing_subscriber::layer::SubscriberExt;
///
/// let subscriber = tracing_subscriber::registry().with(laravel_sentry::layer());
/// let _installed = tracing::subscriber::set_default(subscriber);
/// ```
pub fn layer<S>() -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let wanted = |metadata: &Metadata<'_>| {
        if metadata.is_span() {
            work(metadata).is_some() || metadata.target() == UNTRACED
        } else {
            is_breadcrumb(metadata)
        }
    };

    SentryLayer {
        breadcrumbs: BreadcrumbLayer::new(),
    }
    // Bookkeeping spans are at `debug`.
    .with_filter(filter_fn(wanted).with_max_level_hint(LevelFilter::DEBUG))
}

struct SentryLayer {
    breadcrumbs: BreadcrumbLayer,
}

/// A work span's Sentry scope.
struct WorkHub(Arc<Hub>);

thread_local! {
    /// The work spans this thread has entered, and what to switch back to on leaving them.
    static ENTERED: RefCell<Vec<(Id, HubSwitchGuard)>> = const { RefCell::new(Vec::new()) };

    /// How many bookkeeping spans this thread is inside of.
    static BOOKKEEPING: Cell<usize> = const { Cell::new(0) };
}

/// Whether this thread is doing Laravel's own bookkeeping, whose queries and log lines aren't the
/// application's breadcrumbs.
pub(crate) fn in_bookkeeping() -> bool {
    BOOKKEEPING.get() > 0
}

impl<S> Layer<S> for SentryLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some((kind, name)) = work(attributes.metadata()) else {
            return;
        };
        let Some(span) = ctx.span(id) else {
            return;
        };
        let mut fields = Fields::default();
        attributes.record(&mut fields);

        let hub = Arc::new(Hub::new_from_top(Hub::current()));
        hub.configure_scope(|scope| {
            // The work's breadcrumbs are its own, not those of whatever ran on the thread before.
            scope.clear_breadcrumbs();
            for (field, value) in &fields.0 {
                let tag = if field == name {
                    kind.to_owned()
                } else {
                    format!("{kind}.{field}")
                };
                scope.set_tag(&tag, text(value));
            }
            if let Some(value) = fields.0.get(name) {
                scope.set_transaction(Some(&text(value)));
            }
            scope.set_context(kind, SentryContext::Other(fields.0.into_iter().collect()));
        });
        span.extensions_mut().insert(WorkHub(hub));
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else {
            return;
        };
        if span.metadata().target() == UNTRACED {
            BOOKKEEPING.set(BOOKKEEPING.get() + 1);
        }
        if let Some(WorkHub(hub)) = span.extensions().get::<WorkHub>() {
            let guard = HubSwitchGuard::new(Arc::clone(hub));
            ENTERED.with(|entered| entered.borrow_mut().push((id.clone(), guard)));
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        if ctx
            .metadata(id)
            .is_some_and(|metadata| metadata.target() == UNTRACED)
        {
            BOOKKEEPING.set(BOOKKEEPING.get().saturating_sub(1));
        }
        let left = ENTERED.with(|entered| {
            let mut entered = entered.borrow_mut();
            let position = entered.iter().rposition(|(entered, _)| entered == id)?;

            Some(entered.remove(position))
        });
        // Switches back to the scope the thread was in, outside the borrow.
        drop(left);
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        if is_breadcrumb(event.metadata()) && !in_bookkeeping() {
            self.breadcrumbs.on_event(event, ctx);
        }
    }
}

/// The kind of work a span runs, and the field that names it.
fn work(metadata: &Metadata<'_>) -> Option<(&'static str, &'static str)> {
    WORK.iter()
        .find(|(target, kind, _)| metadata.target() == *target && metadata.name() == *kind)
        .map(|(_, kind, name)| (*kind, *name))
}

/// Log lines at `info` and above, except Laravel's line for a reported error, which is the event
/// itself.
fn is_breadcrumb(metadata: &Metadata<'_>) -> bool {
    metadata.is_event()
        && *metadata.level() <= Level::INFO
        && metadata.target() != "laravel::errors"
}

/// A work span's own fields, without OpenTelemetry's.
#[derive(Default)]
struct Fields(Map<String, Value>);

impl Fields {
    fn record(&mut self, field: &Field, value: Value) {
        if !field.name().contains('.') {
            self.0.insert(field.name().to_owned(), value);
        }
    }
}

impl Visit for Fields {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record(field, value.into());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.record(field, value.into());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record(field, value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record(field, format!("{value:?}").into());
    }
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;

    fn installed() -> tracing::subscriber::DefaultGuard {
        tracing::subscriber::set_default(tracing_subscriber::registry().with(layer()))
    }

    #[test]
    fn a_job_has_a_scope_of_its_own_with_its_breadcrumbs() {
        let _installed = installed();
        let events = sentry::test::with_captured_events(|| {
            tracing::info!("before the job");
            let job = tracing::info_span!(target: "laravel::queue", "job", id = "01J", job = "app::jobs::Charge", connection = "database", queue = "default", attempt = 2, otel.name = "app::jobs::Charge");
            job.in_scope(|| {
                tracing::info!(order = 7, "Charging the order");
                tracing::debug_span!(target: "laravel::untraced", "untraced")
                    .in_scope(|| tracing::info!("Deleting the job"));
                tracing::debug!("too quiet");
                tracing::error!(target: "laravel::errors", "The card was declined");
                sentry::capture_message("failed", sentry::Level::Error);
            });
            sentry::capture_message("after", sentry::Level::Info);
        });

        let [failed, after] = &events[..] else {
            panic!("expected two events, got {events:#?}");
        };
        assert_eq!(failed.tags["job"], "app::jobs::Charge");
        assert_eq!(failed.tags["job.queue"], "default");
        assert_eq!(failed.tags["job.connection"], "database");
        assert_eq!(failed.tags["job.attempt"], "2");
        assert!(!failed.tags.contains_key("job.otel.name"));
        assert_eq!(failed.transaction.as_deref(), Some("app::jobs::Charge"));
        let messages: Vec<_> = failed
            .breadcrumbs
            .iter()
            .map(|breadcrumb| breadcrumb.message.as_deref().unwrap())
            .collect();
        assert_eq!(messages, ["Charging the order"]);

        // Once the job is over, its scope is gone.
        assert!(!after.tags.contains_key("job"));
        assert_eq!(after.breadcrumbs.len(), 1);
    }
}
