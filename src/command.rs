use std::time::Duration;

use laravel::config::Section;
use laravel::console::{Console, command};
use sentry::{Hub, Level};

use crate::SentryConfig;

/// How long the command waits for Sentry to take the test event.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Send a test event to Sentry, and print its event ID
#[command("sentry:test")]
pub async fn send_test_event(console: &mut Console, config: Section<SentryConfig>) -> u8 {
    let hub = Hub::current();
    // Without a DSN of its own, the application has no client, whatever the thread's hub holds.
    let client = hub
        .client()
        .filter(|client| config.dsn.is_some() && client.is_enabled());
    let Some(client) = client else {
        console.error(
            "Sentry is off. Set SENTRY_LARAVEL_DSN or SENTRY_DSN to your project's DSN, from its \
             Client Keys (DSN) settings, and run the command again.",
        );
        return 1;
    };

    let id = hub.capture_message("This is a test event from laravel-sentry.", Level::Error);
    if id.is_nil() {
        console.error("The test event was dropped before it was sent. Is SENTRY_SAMPLE_RATE 0?");
        return 1;
    }
    if !client.flush(Some(TIMEOUT)) {
        console.error(format!(
            "The test event {id} couldn't be sent within {} seconds. Check that this machine can \
             reach Sentry.",
            TIMEOUT.as_secs()
        ));
        return 1;
    }

    console.success(format!("Sent the test event {id} to Sentry."));
    0
}
