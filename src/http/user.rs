use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::auth::Authenticatable;
use laravel::http::Request;
use sentry::User;
use sentry::protocol::IpAddress;

use crate::{SentryConfig, text};

type UserFuture<'a> = Pin<Box<dyn Future<Output = Option<User>> + Send + 'a>>;

/// Finds a request's signed-in user, as Sentry shows them.
pub(crate) type UserResolver = Arc<dyn for<'a> Fn(&'a Request) -> UserFuture<'a> + Send + Sync>;

impl SentryConfig {
    /// Describes the signed-in user of type `U` on each request's events. `map` may fill in the
    /// email and username, which are only sent when `send_default_pii` is on. When it leaves out
    /// the ID, the ID is the user's `auth_id`.
    ///
    /// ```no_run
    /// # #[derive(Clone)] struct User { id: i64, email: String }
    /// # impl laravel::auth::Authenticatable for User {
    /// #     type Id = i64;
    /// #     fn auth_id(&self) -> i64 { self.id }
    /// #     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
    /// #     fn remember_token(&self) -> Option<&str> { None }
    /// # }
    /// # let mut config = laravel_sentry::SentryConfig::default();
    /// config.user_from(|user: &User| sentry::User {
    ///     email: Some(user.email.clone()),
    ///     ..Default::default()
    /// });
    /// ```
    pub fn user_from<U, F>(&mut self, map: F) -> &mut Self
    where
        U: Authenticatable,
        F: Fn(&U) -> User + Send + Sync + 'static,
    {
        let map = Arc::new(map);
        self.user = Some(resolver(move |request| {
            let map = Arc::clone(&map);
            Box::pin(async move {
                let user = request.user::<U>().await.ok().flatten()?;
                let mut described = map(&user);
                if described.id.is_none() {
                    described.id = serde_json::to_value(user.auth_id()).ok().as_ref().map(text);
                }
                Some(described)
            })
        }));
        self
    }
}

/// Gives the closure the signature of a [`UserResolver`], which inference doesn't find by itself.
fn resolver<F>(resolve: F) -> UserResolver
where
    F: for<'a> Fn(&'a Request) -> UserFuture<'a> + Send + Sync + 'static,
{
    Arc::new(resolve)
}

/// The request's user, with only the ID unless `pii` is on. With `pii`, a guest is their IP
/// address.
pub(crate) async fn of(
    request: &Request,
    resolver: Option<&UserResolver>,
    pii: bool,
) -> Option<User> {
    let user = match resolver {
        Some(resolve) => resolve(request).await,
        None => None,
    };
    if !pii {
        return user.map(|user| User {
            id: user.id,
            ..User::default()
        });
    }

    let mut user = user.unwrap_or_default();
    user.ip_address = Some(IpAddress::Exact(request.ip()));
    Some(user)
}
