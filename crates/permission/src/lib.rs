//! Permission layer: per-call gating for tool execution.

mod policy;
mod gate;

pub use policy::{Decision, Policy, Rule, policy_from_config};
pub use gate::Gate;
