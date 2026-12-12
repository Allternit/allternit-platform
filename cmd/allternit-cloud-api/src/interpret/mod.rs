//! Managed Interpret v1. Public types follow docs/INTERPRET_CONTRACT_V1.ts.
mod agency;
mod guest;
mod media;
mod policy;
mod profile;
mod providers;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod transport;
mod types;
mod worker;
pub fn routes(
    state: std::sync::Arc<crate::ApiState>,
) -> axum::Router<std::sync::Arc<crate::ApiState>> {
    routes::routes(state).merge(agency::routes())
}
pub use worker::{erase_user, start};

pub use media::{check_upload_headers, register_upload};

pub use media::verify_upload_completion;
