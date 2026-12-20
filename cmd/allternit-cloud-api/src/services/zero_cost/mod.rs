//! Zero company cost routing: a request that opts in may only run on routes
//! that cost Allternit nothing (a person's own key or their own model host).
//! Anything unknown fails closed.

pub mod errors;
pub mod policy;
pub mod quota;
pub mod registry;

pub use errors::{ReservationState, ZeroCostError};
pub use policy::{
    eligibility, evaluate, from_headers, RouteEligibility, ZeroCostRequest, COST_POLICY_HEADER,
};
pub use registry::{find, routes, BillingClass, RouteRecord};
