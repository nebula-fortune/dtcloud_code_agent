//! Permission layer: per-call gating for tool execution.

pub mod approver;
pub mod arity;
pub mod bash_safety;
mod gate;
mod modes;
mod policy;
pub mod sandbox;

pub use gate::Gate;
pub use modes::{ApprovalPolicy, SandboxMode};
pub use policy::{policy_from_config, Decision, Policy, Rule};
pub use sandbox::Sandbox;
