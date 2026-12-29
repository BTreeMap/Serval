use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use super::error::ApiError;
use crate::auth::{AuthError, Caller};
use crate::state::ControlState;

impl FromRequestParts<ControlState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &ControlState,
    ) -> Result<Self, Self::Rejection> {
        let caller = state.auth.authenticate(&parts.headers).await;
        caller.map_err(|error| {
            // Page asks before it knows how to sign in, and so does anyone: no news for operator.
            if !matches!(error, AuthError::MissingAuthorization) {
                tracing::warn!(%error, "Authentication failed");
            }
            ApiError::Unauthorized
        })
    }
}
