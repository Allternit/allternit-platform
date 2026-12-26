//! Automation tasks and workflows (docs/contracts/CONTRACT-automation-tasks.md).

pub mod canon;
pub mod draft_words;
pub mod driver;
pub mod effects;
pub mod engine;
pub mod errors;
pub mod events;
pub mod from_routine;
pub mod iphone;
pub mod items;
pub mod phone;
pub mod plan;
pub mod refs;
pub mod replay;
pub mod routes;
pub mod starts;
pub mod store;
pub mod sync;
pub mod types;
pub mod validate;

#[cfg(test)]
mod routes_tests;
#[cfg(test)]
mod tests;
