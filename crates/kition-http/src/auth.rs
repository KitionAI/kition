//! The current user: the local profile.
//!
//! Kition Desktop has one person, so every request runs as the local profile
//! (`kition_store::users`). The API token gate (`crate::gate`) decides who may
//! call the runtime at all.

use axum::extract::{FromRef, FromRequestParts};
use http::request::Parts;
use kition_core::AppError;
use kition_store::Db;
use kition_store::users::{self, User};

#[derive(Clone)]
pub struct AuthConfig {
    pub db: Db,
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user: User,
}

impl std::ops::Deref for CurrentUser {
    type Target = User;

    fn deref(&self) -> &User {
        &self.user
    }
}

impl<S> FromRequestParts<S> for CurrentUser
where
    AuthConfig: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(_parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let config = AuthConfig::from_ref(state);
        let user = config.db.run(|conn| users::find_local_user(conn)).await?;
        user.map(|user| CurrentUser { user })
            .ok_or_else(|| AppError::localized_unauthorized("auth.local_user_missing"))
    }
}
