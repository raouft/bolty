//! Google sign-in done by the client itself: code + PKCE on a loopback redirect for desktop
//! apps, the implicit grant through the browser's auth flow for extensions.

mod error;
mod google;
#[cfg(not(target_arch = "wasm32"))]
mod loopback;

pub use error::AuthError;
pub use google::{
    AccessToken, Authorizer, DEFAULT_TIMEOUT, Endpoints, GoogleAuth, Grant, OAuthClient, Pkce,
    SCOPES,
};
#[cfg(not(target_arch = "wasm32"))]
pub use loopback::run_loopback_login;
