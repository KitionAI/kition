//! Runtime identity and health.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use kition_core::runtime_info::{self, CAPABILITIES};
use kition_http::{AuthConfig, ok};
use serde_json::json;

use crate::app::Deps;

impl axum::extract::FromRef<Deps> for AuthConfig {
    fn from_ref(deps: &Deps) -> Self {
        deps.auth()
    }
}

/// Routes outside the API prefix.
pub fn root_router(deps: &Deps) -> Router {
    Router::new()
        .route("/", get(root))
        .route("/health", get(|| async { ok("healthy") }))
        .route("/desktop/runtime", get(desktop_runtime))
        .with_state(deps.clone())
}

async fn root(State(deps): State<Deps>) -> Response {
    ok(json!({
        "app_name": deps.config.name,
        "version": deps.config.version,
        "api_prefix": deps.config.api_prefix,
        "docs_url": "",
    }))
}

async fn desktop_runtime(State(deps): State<Deps>) -> Response {
    let build = runtime_info::current(&deps.config.version);
    ok(json!({
        "pid": std::process::id(),
        "workspace_id": deps.workspace_id,
        "runtime_version": build.runtime_version,
        "protocol_version": build.protocol_version,
        "build_commit": build.build_commit,
        "capabilities": CAPABILITIES,
    }))
}
