//! Permission layer: per-call gating for tool execution.

mod policy;
mod gate;
pub mod sandbox;
pub mod approver;
pub mod bash_safety;

pub use policy::{Decision, Policy, Rule, policy_from_config};
pub use gate::Gate;
pub use sandbox::Sandbox;
