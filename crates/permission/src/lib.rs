//! Permission layer: per-call gating for tool execution.

mod policy;
mod gate;

pub use policy::{Decision, Policy, Rule};
pub use gate::Gate;
