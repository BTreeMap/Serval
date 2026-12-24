use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),
    #[error("Your sign-in has ended. Sign in again.")]
    Unauthorized,
    #[error("Only an admin or the user who created this snippet can open or change it here.")]
    Forbidden,
    #[error("Serval has no snippet with this link.")]
    NotFound,
    #[error("{0}")]
    Conflict(String),
    #[error("This is more than Serval takes at once: 16 MiB.")]
    TooLarge,
    #[error("Serval could not finish this. Try again.")]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    fn status(&self) -> StatusCode {
        match self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Unauthorized => StatusCode::UNAUTHORIZED,
            ApiError::Forbidden => StatusCode::FORBIDDEN,
            ApiError::NotFound => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// Cause goes to log, never to client.
impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        // PostgreSQL text cannot hold NUL. It looks anyway: own scan would cost every new snippet.
        if err.as_database_error().and_then(|e| e.code()).as_deref() == Some("22021") {
            return ApiError::BadRequest(
                "This text contains a NUL character. Remove it.".to_owned(),
            );
        }
        ApiError::Internal(anyhow::Error::new(err))
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status();
        if let ApiError::Internal(cause) = &self {
            tracing::error!(error = %cause, "control plane internal error");
        }
        let body = ErrorBody {
            error: self.to_string(),
        };
        (status, Json(body)).into_response()
    }
}
