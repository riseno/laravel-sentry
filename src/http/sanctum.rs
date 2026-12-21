use std::sync::{Arc, OnceLock};

use laravel::event::Event;
use laravel_sanctum::events::TokenAuthenticated;

/// The ID of the user that a Sanctum token authenticated the current request as. The token's
/// guard runs in route middleware, after `capture_request` has set the scope's user, so the
/// request's events read the ID from here as they are captured.
pub(crate) async fn token_user() -> Arc<OnceLock<String>> {
    laravel::once(|| async { Arc::default() }).await
}

/// Keeps the ID of the user that a Sanctum token authenticated, as sentry-laravel does on
/// Sanctum's `TokenAuthenticated`.
pub(crate) async fn authenticated(event: Event<TokenAuthenticated>) {
    let _ = token_user().await.set(event.token.tokenable_id.to_string());
}
