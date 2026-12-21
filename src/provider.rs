use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::console::crons;
use crate::errors::report;
use crate::{SentryConfig, capture_request, layer};

/// Starts Sentry from [`SentryConfig`] and reports your application's errors to it.
///
/// Register it in `src/app.rs`:
///
/// ```no_run
/// use laravel::Application;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(laravel_sentry::SentryServiceProvider);
/// });
/// # let _ = app;
/// ```
///
/// Without a DSN it only adds `sentry:test`, and logs a warning when the application boots.
#[derive(Debug, Clone, Copy, Default)]
pub struct SentryServiceProvider;

impl ServiceProvider for SentryServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));

        let options = {
            let config = app.config();

            config
                .section::<SentryConfig>()
                .client_options(config.app.env.as_str())
        };
        let Some(options) = options else {
            return;
        };

        // The container keeps the client for as long as the process runs. Dropping the guard
        // when the application exits sends what is still waiting.
        app.instance(sentry::init(options));

        app.errors().report_all(report::report);
        // The route is known inside the groups, and so is the session that says who is signed in.
        app.middleware()
            .web(|web| {
                web.append(capture_request);
            })
            .api(|api| {
                api.append(capture_request);
            });
        app.logging().layer(layer());
        crons::listen(app.events());
        // At dispatch, so a transaction around the request doesn't hold the ID back until it
        // commits, or drop it when it rolls back.
        #[cfg(feature = "sanctum")]
        app.events()
            .listen_at_dispatch(crate::http::sanctum::authenticated);
    }

    fn boot(&self, app: &Container) -> impl Future<Output = laravel::Result<()>> + Send {
        // Logging is installed by now, which it isn't yet in `register`.
        if app.config().section::<SentryConfig>().dsn.is_none() {
            tracing::warn!(
                "Sentry is off: set SENTRY_LARAVEL_DSN or SENTRY_DSN to report errors to Sentry"
            );
        } else {
            // Laravel calls the listener inside the query's span, so the query lands in the scope
            // of the request or job that ran it.
            #[cfg(feature = "database")]
            laravel::db::listen(crate::logging::queries::record);
        }

        std::future::ready(Ok(()))
    }
}
