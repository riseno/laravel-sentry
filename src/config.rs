use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use laravel::config::{Env, Section};
use sentry::types::Dsn;
use sentry::{ClientOptions, EventSamplingStrategy, TracesSamplingStrategy, TransportFactory};

use crate::user::UserResolver;

/// The DSN, the release, the sample rates, and what may be sent.
///
/// Set fields in `with_config` to override the environment. [`user_from`](Self::user_from) and
/// `transport` can only be set there.
#[derive(Clone, Section)]
pub struct SentryConfig {
    /// The project's DSN. Without one, nothing is sent.
    #[env("SENTRY_LARAVEL_DSN", "SENTRY_DSN")]
    pub dsn: Option<Dsn>,
    /// The release, such as a git SHA, that events are filed under.
    #[env("SENTRY_RELEASE")]
    pub release: Option<String>,
    /// The share of error events that is sent, from 0 to 1.
    #[env(with = sample_rate, default = 1.0)]
    pub sample_rate: f32,
    /// The share of transactions started with the `sentry` crate that is sent, from 0 to 1. This
    /// crate starts none: Laravel's own traces go over OTLP.
    #[env(with = traces_sample_rate, default = 0.0)]
    pub traces_sample_rate: f32,
    /// Whether events may carry personal data: the user's email and IP address, cookies, and the
    /// `Authorization` and forwarding headers.
    #[env("SENTRY_SEND_DEFAULT_PII", default = false)]
    pub send_default_pii: bool,
    /// Whether scheduled tasks check in with Sentry Crons.
    #[env("SENTRY_CRONS", default = false)]
    pub crons: bool,
    /// Where events go instead of Sentry's API, such as a `sentry::test::TestTransport`.
    pub transport: Option<Arc<dyn TransportFactory>>,
    pub(crate) user: Option<UserResolver>,
}

impl SentryConfig {
    /// The client's options in `environment`, or `None` without a DSN.
    pub(crate) fn client_options(&self, environment: &str) -> Option<ClientOptions> {
        let mut options = ClientOptions::default();
        options.dsn = Some(self.dsn.clone()?);
        options.release = self.release.clone().map(Into::into);
        options.environment = Some(environment.to_owned().into());
        options.event_sampling_strategy = EventSamplingStrategy::FixedRate(self.sample_rate);
        options.traces_sampling_strategy =
            TracesSamplingStrategy::FixedRate(self.traces_sample_rate);
        options.send_default_pii = self.send_default_pii;
        options.transport = self.transport.clone();
        #[cfg(feature = "opentelemetry")]
        {
            options.before_send = Some(Arc::new(crate::traces::link));
        }

        Some(options)
    }
}

impl fmt::Debug for SentryConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SentryConfig")
            .field("dsn", &self.dsn)
            .field("release", &self.release)
            .field("sample_rate", &self.sample_rate)
            .field("traces_sample_rate", &self.traces_sample_rate)
            .field("send_default_pii", &self.send_default_pii)
            .field("crons", &self.crons)
            .field("transport", &self.transport.is_some())
            .field("user", &self.user.is_some())
            .finish()
    }
}

fn sample_rate(env: &Env) -> Option<f32> {
    env.get::<Rate>("SENTRY_SAMPLE_RATE").map(|rate| rate.0)
}

fn traces_sample_rate(env: &Env) -> Option<f32> {
    env.get::<Rate>("SENTRY_TRACES_SAMPLE_RATE")
        .map(|rate| rate.0)
}

/// A sample rate, which the `sentry` crate takes from 0 to 1.
struct Rate(f32);

impl FromStr for Rate {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.parse() {
            Ok(rate) if (0.0..=1.0).contains(&rate) => Ok(Self(rate)),
            _ => Err("a sample rate is a number from 0 to 1"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(variables: &[(&str, &str)]) -> (SentryConfig, Env) {
        let env = Env::from_iter(variables.iter().copied());

        (SentryConfig::from_env(&env), env)
    }

    #[test]
    fn the_laravel_dsn_wins_over_the_generic_one() {
        let (config, _) = read(&[
            ("SENTRY_LARAVEL_DSN", "https://laravel@sentry.invalid/1"),
            ("SENTRY_DSN", "https://generic@sentry.invalid/2"),
        ]);
        assert_eq!(config.dsn.unwrap().public_key(), "laravel");

        let (config, _) = read(&[("SENTRY_DSN", "https://generic@sentry.invalid/2")]);
        assert_eq!(config.dsn.unwrap().public_key(), "generic");
    }

    #[test]
    fn the_defaults_send_every_error_and_no_personal_data() {
        let (config, _) = read(&[]);

        assert!(config.dsn.is_none());
        assert!(config.client_options("production").is_none());
        assert_eq!(config.sample_rate, 1.0);
        assert_eq!(config.traces_sample_rate, 0.0);
        assert!(!config.send_default_pii);
        assert!(!config.crons);
    }

    #[test]
    fn the_options_come_from_the_environment() {
        let (config, _) = read(&[
            ("SENTRY_DSN", "https://public@sentry.invalid/1"),
            ("SENTRY_RELEASE", "4f9c2e1"),
            ("SENTRY_SAMPLE_RATE", "0.5"),
            ("SENTRY_TRACES_SAMPLE_RATE", "0.1"),
        ]);
        let options = config.client_options("staging").unwrap();

        assert_eq!(options.environment.as_deref(), Some("staging"));
        assert_eq!(options.release.as_deref(), Some("4f9c2e1"));
        assert!(matches!(
            options.event_sampling_strategy,
            EventSamplingStrategy::FixedRate(0.5)
        ));
        assert!(matches!(
            options.traces_sampling_strategy,
            TracesSamplingStrategy::FixedRate(0.1)
        ));
        assert!(!options.send_default_pii);
    }

    #[test]
    fn a_bad_dsn_or_rate_stops_the_application_from_starting() {
        let (_, env) = read(&[("SENTRY_DSN", "not a dsn"), ("SENTRY_SAMPLE_RATE", "2")]);
        let problems = env.validate().unwrap_err().to_string();

        assert!(problems.contains("SENTRY_DSN"), "{problems}");
        assert!(problems.contains("SENTRY_SAMPLE_RATE"), "{problems}");
    }
}
