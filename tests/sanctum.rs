//! The user on the events of requests that a laravel-sanctum token authenticates. Sanctum's guard
//! runs in route middleware, after `capture_request`, so these events get the user's ID from
//! Sanctum's `TokenAuthenticated`. The session guard's user, known before, still comes from
//! `user_from`.

mod common;

use std::sync::Arc;

use laravel::auth::{Auth, Authenticatable, RememberToken};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::http::{Next, Request, Response, middleware};
use laravel::model::{self, model};
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_sanctum::{HasApiTokens, PersonalAccessToken, SanctumServiceProvider, authenticate};
use laravel_sentry::{SentryConfig, capture_request};
use sentry::protocol::IpAddress;
use sentry::test::TestTransport;

use common::{database_url, only};

laravel::db::migrations!(fn migrations = "tests/app/database/migrations");

const PHONE: &str = "+447700900123";

#[derive(Debug, thiserror::Error)]
#[error("The card was declined")]
struct Declined;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    #[auth(username)]
    pub phone: String,
    #[serde(skip)]
    pub password: Option<PasswordHash>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl HasApiTokens for User {
    type Token = PersonalAccessToken;
}

async fn pay() -> laravel::Result<&'static str> {
    Err(Declined.into())
}

async fn log_in(auth: Auth<User>) -> laravel::Result<&'static str> {
    let user = User::query().first_or_fail().await?;
    auth.login(&user).await?;

    Ok("signed in")
}

/// Runs the rest of the request in a transaction, as laravel-organization's row-level security
/// does.
#[middleware]
async fn in_transaction(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::db::transaction(async move |_| Ok(next.run(request).await)).await
}

fn configure(transport: &Arc<TestTransport>) -> ApplicationBuilder {
    common::configure(transport)
        .with_migrations(migrations())
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", database_url())
        .with_providers(|providers| {
            providers.add(SanctumServiceProvider::new().guard::<User>());
        })
        // An app that signs users in by their phone number might name them by it.
        .with_config(|config, _| {
            config
                .section_mut::<SentryConfig>()
                .user_from(|user: &User| sentry::User {
                    username: Some(user.phone.clone()),
                    ..Default::default()
                });
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/login", log_in);
                route.get("/pay", pay);
            });
            routing.api(|route| {
                route.get("/pay", pay).middleware(authenticate::<User>());
                route
                    .get("/organization/pay", pay)
                    .middleware(in_transaction)
                    .middleware(authenticate::<User>());
                route.get("/guest/pay", pay);
            });
            // The guard runs before `capture_request` here.
            routing.routes(|route| {
                route
                    .get("/hooks/pay", pay)
                    .middleware(authenticate::<User>())
                    .middleware(capture_request);
            });
        })
        .refresh_database()
}

/// The user, and a token that signs them in.
async fn sign_up(app: &Application) -> laravel::Result<(User, String)> {
    app.scope(async || {
        let user = User::create().phone(PHONE).await?;
        let token = user.create_token("phone").await?.plain_text_token;

        Ok((user, token))
    })
    .await
}

#[track_caller]
fn assert_no_phone(event: &sentry::protocol::Event<'_>) {
    let sent = serde_json::to_string(event).unwrap();
    assert!(!sent.contains(PHONE), "the phone number was sent: {sent}");
}

#[laravel::test]
async fn a_token_request_is_reported_with_only_the_users_id() -> laravel::Result<()> {
    let transport = TestTransport::new();
    let app = configure(&transport).create();
    let (user, token) = sign_up(&app).await?;

    for path in ["/api/pay", "/api/organization/pay", "/hooks/pay"] {
        app.get(path).token(&token).await.assert_server_error();

        let event = only(&transport);
        assert_eq!(event.transaction.as_deref(), Some(&*format!("GET {path}")));
        let sent = event.user.clone().unwrap();
        assert_eq!(sent.id, Some(user.id.to_string()), "{path}");
        assert_eq!((sent.username, sent.ip_address), (None, None), "{path}");
        assert_no_phone(&event);
    }

    Ok(())
}

#[laravel::test]
async fn with_personal_data_a_token_request_adds_the_address_to_the_id() -> laravel::Result<()> {
    let transport = TestTransport::new();
    let app = configure(&transport)
        .with_env("SENTRY_SEND_DEFAULT_PII", "true")
        .create();
    let (user, token) = sign_up(&app).await?;

    app.get("/api/pay")
        .token(&token)
        .await
        .assert_server_error();

    let sent = only(&transport).user.unwrap();
    assert_eq!(sent.id, Some(user.id.to_string()));
    assert!(matches!(sent.ip_address, Some(IpAddress::Exact(_))));

    Ok(())
}

#[laravel::test]
async fn a_guest_after_a_token_request_has_no_user() -> laravel::Result<()> {
    let transport = TestTransport::new();
    let app = configure(&transport).create();
    let (_, token) = sign_up(&app).await?;

    app.get("/api/pay")
        .token(&token)
        .await
        .assert_server_error();
    transport.fetch_and_clear_events();
    app.get("/api/guest/pay").await.assert_server_error();

    assert_eq!(only(&transport).user, None);

    Ok(())
}

#[laravel::test]
async fn the_session_guards_user_is_still_reported() -> laravel::Result<()> {
    let transport = TestTransport::new();
    let app = configure(&transport).create();
    let (user, _) = sign_up(&app).await?;

    let signed_in = app.get("/login").await;
    signed_in.assert_ok();
    app.get("/pay")
        .with_cookies_from(&signed_in)
        .await
        .assert_server_error();

    let event = only(&transport);
    let sent = event.user.clone().unwrap();
    assert_eq!(sent.id, Some(user.id.to_string()));
    assert_eq!(sent.username, None);
    assert_no_phone(&event);

    Ok(())
}
