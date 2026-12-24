use axum::extract::FromRequestParts;
use axum::http::request::Parts;

use super::error::ApiError;
use crate::auth::AuthError;
use crate::state::ControlState;

#[derive(Debug, Clone)]
pub struct Caller {
    pub user_id: String,
    /// For display only: never identity, never stored.
    pub email: Option<String>,
    /// `AUTH_MODE=none`: admin without a row.
    pub superuser: bool,
}

impl FromRequestParts<ControlState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &ControlState,
    ) -> Result<Self, Self::Rejection> {
        let identity = state
            .auth
            .authenticate(&parts.headers)
            .await
            .map_err(|e| match e {
                AuthError::MissingAuthorization | AuthError::MalformedAuthorization => {
                    ApiError::Unauthorized
                }
                AuthError::InvalidToken(_) => ApiError::Unauthorized,
            })?;

        Ok(Caller {
            user_id: identity.user_id,
            email: identity.email,
            superuser: identity.dev_superuser,
        })
    }
}
