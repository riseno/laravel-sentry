use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::http::{Next, Request, Response, middleware};
use sentry::protocol::{self, Url};
use sentry::{Hub, SentryFutureExt};

use crate::SentryConfig;
use crate::http::user;

/// Cookies, which are never sent.
const COOKIES: [&str; 2] = ["cookie", "set-cookie"];

/// Words in the names of headers that carry credentials, such as `Authorization`,
/// `Proxy-Authorization`, `X-Auth-Token`, `X-CSRF-Token` or `Stripe-Signature`. These headers are
/// never sent, and neither is a header whose name ends in `key`, such as `X-Api-Key`.
const CREDENTIAL_WORDS: [&str; 8] = [
    "auth",
    "token",
    "secret",
    "password",
    "session",
    "signature",
    "csrf",
    "xsrf",
];

/// Headers that carry the client's address, sent only when `send_default_pii` is on.
const ADDRESS_HEADERS: [&str; 7] = [
    "forwarded",
    "x-forwarded-for",
    "x-real-ip",
    "x-client-ip",
    "cf-connecting-ip",
    "true-client-ip",
    "fastly-client-ip",
];

/// Gives the request a Sentry scope of its own: its events carry the method, the URL without the
/// query string, the route, the request ID, the headers and the signed-in user. The body is never
/// sent. With the `sanctum` feature, a request that a laravel-sanctum token authenticates carries
/// the token's user ID, whichever middleware runs first.
///
/// [`SentryServiceProvider`](crate::SentryServiceProvider) adds it to the `web` and `api` groups,
/// where the route and the session are known. Add it to routes outside them yourself:
///
/// ```no_run
/// # async fn hook() -> &'static str { "ok" }
/// # fn routes(route: &mut laravel::routing::Router) {
/// route.post("/hooks/stripe", hook).middleware(laravel_sentry::capture_request);
/// # }
/// ```
#[middleware]
pub async fn capture_request(request: Request, next: Next) -> Response {
    let parent = Hub::current();
    let Some(client) = parent.client().filter(|client| client.is_enabled()) else {
        return next.run(request).await;
    };
    let pii = client.options().send_default_pii;

    let resolver = laravel::config()
        .get::<SentryConfig>()
        .and_then(|config| config.user.clone());
    let user = user::of(&request, resolver.as_ref(), pii).await;
    let described = describe(&request, pii);
    #[cfg(feature = "sanctum")]
    let token_user = crate::http::sanctum::token_user().await;

    let hub = Arc::new(Hub::new_from_top(parent));
    hub.configure_scope(|scope| {
        scope.clear_breadcrumbs();
        let route = request.current_route();
        let pattern = route.map_or_else(|| request.path(), |route| route.uri());
        scope.set_transaction(Some(&format!("{} {pattern}", request.method())));
        if let Some(route) = route {
            scope.set_tag("route", route.handler());
        }
        if let Some(id) = request.id() {
            scope.set_tag("request_id", id);
        }
        scope.set_user(user);
        scope.add_event_processor(move |mut event| {
            event.request.get_or_insert_with(|| described.clone());
            #[cfg(feature = "sanctum")]
            if let Some(id) = token_user.get() {
                let user = event.user.get_or_insert_with(Default::default);
                user.id.get_or_insert_with(|| id.clone());
            }
            Some(event)
        });
    });

    next.run(request).bind_hub(hub).await
}

/// The request as its events describe it.
fn describe(request: &Request, pii: bool) -> protocol::Request {
    let mut headers = BTreeMap::<String, String>::new();
    for (name, value) in request.headers() {
        let Ok(value) = value.to_str() else {
            continue;
        };
        let name = name.as_str();
        if carries_credentials(name) || (!pii && ADDRESS_HEADERS.contains(&name)) {
            continue;
        }
        headers
            .entry(name.to_owned())
            .and_modify(|joined| {
                joined.push_str(", ");
                joined.push_str(value);
            })
            .or_insert_with(|| value.to_owned());
    }

    protocol::Request {
        url: Url::parse(&request.url()).ok(),
        method: Some(request.method().to_string()),
        headers,
        ..protocol::Request::default()
    }
}

/// Whether a header, by its lowercase name, carries a credential.
fn carries_credentials(name: &str) -> bool {
    COOKIES.contains(&name)
        || name.ends_with("key")
        || CREDENTIAL_WORDS.iter().any(|word| name.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CREDENTIALS: [&str; 9] = [
        "authorization",
        "proxy-authorization",
        "cookie",
        "set-cookie",
        "x-csrf-token",
        "x-xsrf-token",
        "x-api-key",
        "x-auth-token",
        "stripe-signature",
    ];

    fn request() -> Request {
        let mut request = http::Request::get("https://shop.test/orders/7?token=secret")
            .header("accept", "text/html")
            .header("x-forwarded-for", "203.0.113.5");
        for header in CREDENTIALS {
            request = request.header(header, "secret");
        }

        Request::from_http(request.body(Default::default()).unwrap())
    }

    #[test]
    fn credentials_and_addresses_stay_out_without_pii() {
        let described = describe(&request(), false);

        assert_eq!(described.method.as_deref(), Some("GET"));
        assert_eq!(
            described.url.unwrap().as_str(),
            "https://shop.test/orders/7"
        );
        assert_eq!(described.headers["accept"], "text/html");
        assert!(!described.headers.contains_key("x-forwarded-for"));
        for header in CREDENTIALS {
            assert!(!described.headers.contains_key(header), "{header} was sent");
        }
        assert!(described.query_string.is_none());
        assert!(described.cookies.is_none());
        assert!(described.data.is_none());
    }

    #[test]
    fn pii_sends_the_clients_address_but_never_credentials() {
        let described = describe(&request(), true);

        assert_eq!(described.headers["x-forwarded-for"], "203.0.113.5");
        for header in CREDENTIALS {
            assert!(!described.headers.contains_key(header), "{header} was sent");
        }
        assert!(described.query_string.is_none());
        assert_eq!(
            described.url.unwrap().as_str(),
            "https://shop.test/orders/7"
        );
    }
}
