//! The fonts installed on this computer, lent to the kit editors (Kit UI protocol capability
//! `lend-fonts`, engine contract E9b), from the source the kits' headless executables are lent
//! (`KitManager::with_fonts`), so a person and an agent see one layout (KHP A26). Without one no
//! family and no face is answered.
//!
//! - `GET /kits/fonts`: the families;
//! - `POST /kits/fonts/match`: the faces for the families a document names, each with the name its
//!   file is read by;
//! - `GET /kits/fonts/{font}`: a font file a match named. No answer names a path.
//!
//! kition-sdk's `kition-kits-http` serves the same for `kition gateway`; the page's side of both is
//! `fontsOver` of `@kition/sdk/host`.

use std::sync::Arc;

use axum::Router;
use axum::extract::{FromRef, Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use http::header;
use kition_core::{AppError, AppResult};
use kition_http::{AuthConfig, CurrentUser, JsonBody, ok};
use kition_kit_host::HostFonts;
use kition_kit_process_protocol::types::{FontsListResult, FontsMatchParams, FontsMatchResult};

use crate::KitsState;

#[derive(Clone)]
struct Lent {
    auth: AuthConfig,
    fonts: Option<Arc<HostFonts>>,
}

impl FromRef<Lent> for AuthConfig {
    fn from_ref(state: &Lent) -> Self {
        state.auth.clone()
    }
}

pub(crate) fn router(state: &KitsState) -> Router {
    let fonts = state
        .kits
        .fonts()
        .map(|source| Arc::new(HostFonts::new(source)));
    Router::new()
        .route("/kits/fonts", get(list))
        .route("/kits/fonts/match", post(matched))
        .route("/kits/fonts/{font}", get(read))
        .with_state(Lent {
            auth: state.auth.clone(),
            fonts,
        })
}

/// Runs `work` on the lent fonts where it may block: the first look at the computer's fonts takes a
/// while, and a font file may be large. `None` when none are lent.
async fn with<T: Send + 'static>(
    lent: Lent,
    work: impl FnOnce(&HostFonts) -> T + Send + 'static,
) -> AppResult<Option<T>> {
    let Some(fonts) = lent.fonts else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || work(&fonts))
        .await
        .map(Some)
        .map_err(|error| AppError::internal(format!("the fonts could not be read: {error}")))
}

async fn list(State(lent): State<Lent>, _user: CurrentUser) -> AppResult<Response> {
    let none = FontsListResult {
        font_families: Vec::new(),
    };
    Ok(ok(with(lent, HostFonts::list).await?.unwrap_or(none)))
}

async fn matched(
    State(lent): State<Lent>,
    _user: CurrentUser,
    JsonBody(uses): JsonBody<FontsMatchParams>,
) -> AppResult<Response> {
    let faces = with(lent, move |fonts| fonts.matched(&uses)).await?;
    Ok(ok(faces.unwrap_or(FontsMatchResult { faces: Vec::new() })))
}

async fn read(
    State(lent): State<Lent>,
    _user: CurrentUser,
    Path(font): Path<String>,
) -> AppResult<Response> {
    match with(lent, move |fonts| fonts.file(&font)).await?.flatten() {
        Some(Ok(bytes)) => Ok((
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response()),
        Some(Err(error)) => Err(AppError::internal(format!(
            "the font file could not be read: {}",
            error.kind()
        ))),
        None => Err(AppError::not_found("no font is lent under this name")),
    }
}
