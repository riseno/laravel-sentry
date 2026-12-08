use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::http::{Next, Request, Response, middleware};
use sentry::protocol::{self, Url};
use sentry::{Hub, SentryFutureExt};

use crate::{SentryConfig, user};

/// Headers that carry credentials or the client's address, sent only when `send_default_pii` is
/// on.
const PRIVATE_HEADERS: [&str; 11] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-csrf-token",
    "x-xsrf-token",
    "x-api-key",
    "forwarded",
    "x-forwarded-for",
    "x-real-ip",
    "cf-connecting-ip",
    "true-client-ip",
];

/// Gives the request a Sentry scope of its own: its events carry the method, the URL without the
/// query string, the route, the request ID, the headers and the signed-in user. The body is never
/// sent.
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
        if !pii && PRIVATE_HEADERS.contains(&name.as_str()) {
            continue;
        }
        headers
            .entry(name.as_str().to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request::from_http(
            http::Request::get("https://shop.test/orders/7?token=secret")
                .header("accept", "text/html")
                .header("authorization", "Bearer secret")
                .header("cookie", "session=secret")
                .header("x-forwarded-for", "203.0.113.5")
                .body(Default::default())
                .unwrap(),
        )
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
        for header in ["authorization", "cookie", "x-forwarded-for"] {
            assert!(!described.headers.contains_key(header), "{header} was sent");
        }
        assert!(described.query_string.is_none());
        assert!(described.cookies.is_none());
        assert!(described.data.is_none());
    }

    #[test]
    fn pii_lets_credentials_through_but_never_the_query_string() {
        let described = describe(&request(), true);

        assert_eq!(described.headers["authorization"], "Bearer secret");
        assert_eq!(described.headers["cookie"], "session=secret");
        assert!(described.query_string.is_none());
        assert_eq!(
            described.url.unwrap().as_str(),
            "https://shop.test/orders/7"
        );
    }
}
