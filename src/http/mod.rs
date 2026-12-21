//! The middleware that gives each request a scope of its own, with its signed-in user.

pub(crate) mod request;
#[cfg(feature = "sanctum")]
pub(crate) mod sanctum;
pub(crate) mod user;
