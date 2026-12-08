use std::collections::HashMap;
use std::future::{Ready, ready};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use laravel::event::{Dispatcher, Event};
use laravel::schedule::TaskInfo;
use laravel::schedule::events::{ScheduledTaskFinished, ScheduledTaskStarting};
use sentry::Hub;
use sentry::protocol::{
    Envelope, MonitorCheckIn, MonitorCheckInStatus, MonitorConfig, MonitorSchedule,
};
use sentry::types::Uuid;

/// The longest monitor slug Sentry takes.
const SLUG_LENGTH: usize = 50;

/// Checks each scheduled task in with Sentry Crons: `in_progress` as it starts, then `ok` or
/// `error` when it finishes. The first check-in creates the monitor, with the task's schedule.
pub(crate) fn listen(events: &mut Dispatcher) {
    // The check-ins of the runs in progress, oldest first, by monitor.
    let running: Arc<Mutex<HashMap<String, Vec<Uuid>>>> = Arc::default();

    events.listen({
        let running = Arc::clone(&running);
        move |event: Event<ScheduledTaskStarting>| -> Ready<()> {
            let id = laravel::str::uuid();
            let check_in = check_in(id, &event.task, MonitorCheckInStatus::InProgress, None);
            lock(&running)
                .entry(check_in.monitor_slug.clone())
                .or_default()
                .push(id);
            send(check_in);
            ready(())
        }
    });
    events.listen(move |event: Event<ScheduledTaskFinished>| -> Ready<()> {
        let result = &event.result;
        let slug = slug(&result.task.name);
        let id = {
            let mut running = lock(&running);
            let id = running.get_mut(&slug).map(|ids| ids.remove(0));
            if running.get(&slug).is_some_and(Vec::is_empty) {
                running.remove(&slug);
            }
            // A run that started before Crons was listening checks in once, when it ends.
            id.unwrap_or_else(laravel::str::uuid)
        };
        let status = if result.succeeded() {
            MonitorCheckInStatus::Ok
        } else {
            MonitorCheckInStatus::Error
        };
        let duration = Duration::from(result.duration).as_secs_f64();
        send(check_in(id, &result.task, status, Some(duration)));
        ready(())
    });
}

fn check_in(
    id: Uuid,
    task: &TaskInfo,
    status: MonitorCheckInStatus,
    duration: Option<f64>,
) -> MonitorCheckIn {
    MonitorCheckIn {
        check_in_id: id,
        monitor_slug: slug(&task.name),
        status,
        environment: None,
        duration,
        // The scheduler reads its cron expressions in UTC.
        monitor_config: MonitorSchedule::from_crontab(&task.expression)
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

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
