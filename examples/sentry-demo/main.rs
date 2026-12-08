//! A Laravel app set up the way the README says, whose home page makes the crate report each case
//! it reports, to watch them arrive in a real Sentry project. `docs/manual-test.md` shows how to
//! run it. The README's setup code is in it word for word, in the modules a Laravel app keeps it in.
//!
//! The users and the queue's jobs live in SQLite, in `database/database.sqlite`.

use std::process::ExitCode;

fn main() -> ExitCode {
    laravel_sentry::report_uncaught_panics();

    app::configure().run()
}

mod app {
    use laravel::foundation::ApplicationBuilder;
    use laravel::model;
    use laravel::prelude::*;
    use laravel_sentry::SentryConfig;
    use laravel_sentry::SentryMonitor;

    use crate::console::prune_users;
    use crate::models::User;
    use crate::routes;

    laravel::db::migrations!(fn migrations = "examples/sentry-demo/database/migrations");

    pub fn configure() -> ApplicationBuilder {
        Application::configure()
            .with_migrations(migrations())
            .with_providers(|providers| {
                providers.add(laravel_sentry::SentryServiceProvider);
            })
            .with_config(|config, _| {
                config
                    .section_mut::<SentryConfig>()
                    .user_from(|user: &User| sentry::User {
                        email: Some(user.email.clone()),
                        username: Some(user.name.clone()),
                        ..Default::default()
                    });
            })
            // Laravel finds the commands and seeders of a crate named `app` on its own.
            .with_services(|app| {
                app.discover(env!("CARGO_CRATE_NAME"));
            })
            .with_seeders(|seeders, _| {
                seeders.discover(env!("CARGO_CRATE_NAME"));
            })
            .with_auth(|auth, _| {
                auth.session::<model::Users<User>>();
            })
            .with_routing(|routing, _| {
                routing.web(routes::web);
                routing.api(routes::api);
            })
            .with_schedule(|schedule, _| {
                schedule
                    .command("reports:send")
                    .every_minute()
                    .sentry_monitor();
                schedule
                    .call(prune_users)
                    .every_minute()
                    .sentry_monitor_as("prune-users");
            })
    }
}

mod routes {
    use laravel::prelude::*;

    use crate::handlers::{home, scenarios};

    pub fn web(route: &mut Router) {
        route.get("/", home::show);
        route.post("/login", home::login);
        route.post("/logout", home::logout);
        route.get("/error", scenarios::server_error);
        route.get("/panic", scenarios::panic);
        route.get("/thread-panic", scenarios::thread_panic);
        route.get("/missing", scenarios::missing);
        route.post("/job", scenarios::job);
        route.get("/breadcrumbs", scenarios::breadcrumbs);
    }

    /// The `api` group passes the `Cookie` header on as it was sent, where the `web` group's cookie
    /// decryption drops the cookies it didn't set.
    pub fn api(route: &mut Router) {
        route.get("/error", scenarios::server_error);
        route.get("/invalid", scenarios::invalid);
    }
}

mod handlers {
    pub mod home {
        use laravel::auth::Auth;
        use laravel::prelude::*;
        use laravel::view::Html;

        use crate::models::User;
        use crate::seeders::DEMO_EMAIL;

        /// The scenarios, each with what Sentry should show for it.
        pub async fn show(auth: Auth<User>, session: Session) -> laravel::Result<Html> {
            let token = session.token();
            let status = session
                .get::<String>("status")
                .map(|status| format!("<p><strong>{status}</strong></p>"))
                .unwrap_or_default();
            let user = match auth.user().await? {
                Some(user) => format!(
                    "<p>Signed in as {} ({}). Errors from here on carry the user's ID, and their \
                     email and IP address when SENTRY_SEND_DEFAULT_PII is true. {}</p>",
                    user.name,
                    user.email,
                    button("/logout", "Log out", &token)
                ),
                None => format!(
                    "<p>Not signed in. {}</p>",
                    button("/login", "Log in as the demo user", &token)
                ),
            };
            let job = button("/job", "Queue a job that always fails", &token);

            Ok(Html::raw(format!(
                r#"<!doctype html><meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>laravel-sentry demo</title><h1>laravel-sentry demo</h1>{status}{user}
                <ol>
                <li><a href="/error">Server error</a>: an <code>error</code> issue,
                <code>CardDeclined: The card was declined</code>, with the request, the
                <code>route</code> and <code>request_id</code> tags, and the user once you're
                signed in.</li>
                <li><a href="/panic">Panic in a handler</a>: one <code>fatal</code> issue,
                <code>panic: the disk is full</code>, at its line in <code>main.rs</code>, with the
                request.</li>
                <li><a href="/thread-panic">Panic in a thread of its own</a>: one
                <code>fatal</code> issue, <code>panic: the report thread gave up</code>, without a
                request.</li>
                <li><a href="/missing">Not found (404)</a> and
                <a href="/api/invalid">failed validation (422)</a>: nothing.</li>
                <li>{job} Three attempts in the worker's log, then one <code>error</code> issue,
                <code>WarehouseDown</code>, with the tags <code>job</code>, <code>job.queue</code>,
                <code>job.connection</code> and <code>job.attempt</code> = 3.</li>
                <li>Every minute, with the scheduler running: the Crons monitors
                <code>reports-send</code>, ok, and <code>prune-users</code>, error, and an
                <code>error</code> issue, <code>UsersLocked</code>, for each failed run.</li>
                <li><a href="/breadcrumbs">Breadcrumbs</a>: an <code>error</code> issue,
                <code>NoCustomer</code>, whose breadcrumbs are the log line
                <code>Looking up the order's customer</code> and the query
                <code>SELECT COUNT(*) FROM users WHERE email = ?</code>, without
                <code>hidden@example.com</code>.</li>
                </ol>
                <p><code>/api/error</code> fails as <code>/error</code> does, and takes the
                <code>Cookie</code> header as sent, for the curl check in
                <code>docs/manual-test.md</code>.</p>"#
            )))
        }

        pub async fn login(auth: Auth<User>) -> laravel::Result<Redirect> {
            let user = User::query()
                .filter(User::email.eq(DEMO_EMAIL))
                .first_or_fail()
                .await?;
            auth.login(&user).await?;

            Ok(Redirect::to("/"))
        }

        pub async fn logout(auth: Auth<User>) -> laravel::Result<Redirect> {
            auth.logout().await?;

            Ok(Redirect::to("/"))
        }

        fn button(action: &str, label: &str, token: &str) -> String {
            format!(
                r#"<form method="POST" action="{action}" style="display: inline">
                <input type="hidden" name="_token" value="{token}">
                <button>{label}</button></form>"#
            )
        }
    }

    pub mod scenarios {
        use laravel::db;
        use laravel::prelude::*;
        use laravel::validation::invalid;

        use crate::jobs::SyncStock;

        #[derive(Debug, thiserror::Error)]
        #[error("The card was declined")]
        struct CardDeclined;

        #[derive(Debug, thiserror::Error)]
        #[error("The order has no customer")]
        struct NoCustomer;

        pub async fn server_error() -> laravel::Result<&'static str> {
            Err(CardDeclined.into())
        }

        pub async fn panic() -> &'static str {
            panic!("the disk is full")
        }

        /// A panic Laravel doesn't catch, which `report_uncaught_panics` reports.
        pub async fn thread_panic() -> Redirect {
            std::thread::spawn(|| panic!("the report thread gave up"));

            Redirect::to("/").with("status", "A thread of its own panicked.")
        }

        pub async fn missing() -> laravel::Result<&'static str> {
            Err(laravel::abort(404))
        }

        pub async fn invalid() -> laravel::Result<&'static str> {
            invalid!(email => "That email is already invited.");
        }

        pub async fn job() -> laravel::Result<Redirect> {
            SyncStock.dispatch().await?;

            Ok(Redirect::to("/").with("status", "Queued SyncStock, which fails 3 times."))
        }

        /// A log line and a query with a bound value, then an error, whose event carries them as
        /// breadcrumbs.
        pub async fn breadcrumbs() -> laravel::Result<&'static str> {
            let email = "hidden@example.com";
            tracing::info!(order = 1042, "Looking up the order's customer");
            db::query!("SELECT COUNT(*) FROM users WHERE email = {email}")
                .scalar::<i64>()
                .await?;

            Err(NoCustomer.into())
        }
    }
}

mod jobs {
    use laravel::queue::{Queueable, job};

    #[derive(Debug, thiserror::Error)]
    #[error("The warehouse API is down")]
    struct WarehouseDown;

    /// Fails on each of its three attempts.
    #[derive(Queueable)]
    pub struct SyncStock;

    #[job(tries = 3)]
    impl SyncStock {
        async fn handle(self) -> laravel::Result<()> {
            tracing::info!("Syncing the stock with the warehouse");

            Err(WarehouseDown.into())
        }
    }
}

mod console {
    use laravel::console::{Console, command};

    #[derive(Debug, thiserror::Error)]
    #[error("The users table is locked")]
    struct UsersLocked;

    /// Send the reports, which the scheduler does every minute
    #[command("reports:send")]
    pub async fn send_reports(console: &mut Console) -> laravel::Result<()> {
        console.info("Sent the reports.");

        Ok(())
    }

    /// The scheduled task that fails every minute.
    pub async fn prune_users() -> laravel::Result<()> {
        Err(UsersLocked.into())
    }
}

mod models {
    use laravel::auth::{Authenticatable, RememberToken};
    use laravel::hash::PasswordHash;
    use laravel::model::model;
    use laravel::time::Timestamp;

    #[model]
    #[derive(Authenticatable)]
    pub struct User {
        pub id: i64,
        pub name: String,
        pub email: String,
        #[serde(skip)]
        pub password: PasswordHash,
        #[serde(skip)]
        pub remember_token: Option<RememberToken>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }
}

mod seeders {
    use laravel::db::seeder;
    use laravel::model::create;

    use crate::models::User;

    pub const DEMO_EMAIL: &str = "demo@example.com";

    /// The demo user, whom the home page logs in.
    #[seeder(default)]
    pub async fn database() -> laravel::Result<()> {
        create!(User {
            name: "Demo User",
            email: DEMO_EMAIL,
            password: "password",
        })
        .await?;

        Ok(())
    }
}
