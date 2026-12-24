mod error;
mod extract;
mod finish;
mod handlers;
mod pagination;
mod sent;
mod static_files;

use axum::Router;
use axum::routing::{get, post};

pub use error::ApiError;

use crate::state::ControlState;

pub fn router(state: ControlState) -> Router {
    Router::new()
        .route("/api/auth-info", get(handlers::auth_info))
        .route("/api/me", get(handlers::me))
        .route(
            "/api/snippets",
            get(handlers::list_snippets).post(handlers::create_snippet),
        )
        .route(
            "/api/snippets/{id}",
            get(handlers::get_snippet).patch(handlers::update_snippet),
        )
        .route(
            "/api/snippets/{id}/versions/{hash}",
            get(handlers::get_version),
        )
        .route(
            "/api/snippets/{id}/history",
            get(handlers::get_snippet_history),
        )
        .route(
            "/api/snippets/{id}/restore",
            post(handlers::restore_snippet),
        )
        .fallback(static_files::serve)
        .with_state(state)
}
