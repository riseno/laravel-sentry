use std::future::{Ready, ready};
use std::time::Duration;

use laravel::context;
use laravel::event::{Dispatcher, Event};
use laravel::schedule::events::{ScheduledTaskFinished, ScheduledTaskStarting};
use laravel::schedule::{Task, TaskInfo};
use sentry::Hub;
use sentry::protocol::{
    Envelope, MonitorCheckIn, MonitorCheckInStatus, MonitorConfig, MonitorSchedule,
};
use sentry::types::Uuid;

/// The hidden context value that marks a monitored run: its slug, unless it is the task's name,
/// and its check-in ID.
const MONITOR: &str = "sentry.monitor";

/// The longest monitor slug Sentry takes.
const SLUG_LENGTH: usize = 50;

/// Checks a scheduled task in with Sentry Crons, as `->sentryMonitor()` does in PHP.
///
/// ```no_run
/// use laravel_sentry::SentryMonitor;
///
/// laravel::Application::configure().with_schedule(|schedule, _| {
///     schedule.command("reports:send").daily().sentry_monitor();
///     schedule
///         .command("users:prune")
///         .hourly()
///         .sentry_monitor_as("prune-users");
/// });
/// ```
///
/// Each run checks in `in_progress` as it starts, then `ok` or `error` when it finishes. The first
/// check-in creates the monitor, with the task's cron expression in UTC.
pub trait SentryMonitor {
    /// Checks the task in, under a slug made from its name.
    fn sentry_monitor(&mut self) -> &mut Self;

    /// Checks the task in under `slug`.
    fn sentry_monitor_as(&mut self, slug: impl Into<String>) -> &mut Self;
}

impl SentryMonitor for Task {
    fn sentry_monitor(&mut self) -> &mut Self {
        monitor(self, None)
    }

    fn sentry_monitor_as(&mut self, slug: impl Into<String>) -> &mut Self {
        monitor(self, Some(slug.into()))
    }
}

/// Marks each run of the task as monitored. The scheduler checks `when` predicates in the run's
/// own context, before it dispatches the run's events, so the mark is there for the listeners.
fn monitor(task: &mut Task, slug: Option<String>) -> &mut Task {
    task.when(move || {
        context::add_hidden(MONITOR, (&slug, laravel::str::uuid()));
        ready(true)
    })
}

/// Sends the check-ins of the monitored runs.
pub(crate) fn listen(events: &mut Dispatcher) {
    events.listen(|event: Event<ScheduledTaskStarting>| -> Ready<()> {
        if let Some((slug, id)) = monitored(&event.task) {
            send(check_in(
                id,
                slug,
                &event.task.expression,
                MonitorCheckInStatus::InProgress,
                None,
            ));
        }
        ready(())
    });
    events.listen(|event: Event<ScheduledTaskFinished>| -> Ready<()> {
        let result = &event.result;
        if let Some((slug, id)) = monitored(&result.task) {
            let status = if result.succeeded() {
                MonitorCheckInStatus::Ok
            } else {
                MonitorCheckInStatus::Error
            };
            let duration = Duration::from(result.duration).as_secs_f64();
            send(check_in(
                id,
                slug,
                &result.task.expression,
                status,
                Some(duration),
            ));
        }
        ready(())
    });
}

/// The slug and check-in ID of this run, when its task is monitored.
fn monitored(task: &TaskInfo) -> Option<(String, Uuid)> {
    let (slug, id) = context::get_hidden::<(Option<String>, Uuid)>(MONITOR)?;

    Some((slug.unwrap_or_else(|| self::slug(&task.name)), id))
}

fn check_in(
    id: Uuid,
    slug: String,
    expression: &str,
    status: MonitorCheckInStatus,
    duration: Option<f64>,
) -> MonitorCheckIn {
    MonitorCheckIn {
        check_in_id: id,
        monitor_slug: slug,
        status,
        environment: None,
        duration,
        // The scheduler reads its cron expressions in UTC.
        monitor_config: MonitorSchedule::from_crontab(expression)
            .ok()
            .map(|schedule| MonitorConfig {
                schedule,
                checkin_margin: None,
                max_runtime: None,
                timezone: Some("UTC".to_owned()),
                failure_issue_threshold: None,
                recovery_threshold: None,
            }),
    }
}

fn send(mut check_in: MonitorCheckIn) {
    let Some(client) = Hub::current().client() else {
        return;
    };
    check_in.environment = client.options().environment.as_deref().map(str::to_owned);

    let mut envelope = Envelope::new();
    envelope.add_item(check_in);
    client.send_envelope(envelope);
}

/// A monitor slug for a task's name: lowercase letters and digits, with a dash for anything else.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(SLUG_LENGTH);

    slug.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_the_name_in_lowercase_with_dashes() {
        assert_eq!(slug("app::console::prune_users"), "app-console-prune-users");
        assert_eq!(slug("reports:generate --daily"), "reports-generate-daily");
        assert_eq!(slug("Send Emails!"), "send-emails");
        assert_eq!(slug(&"a".repeat(80)).len(), SLUG_LENGTH);
    }
}
