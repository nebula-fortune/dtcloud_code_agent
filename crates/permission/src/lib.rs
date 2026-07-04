//! Permission layer: per-call gating for tool execution.

pub mod approver;
pub mod arity;
pub mod bash_safety;
mod gate;
mod modes;
pub mod network;
mod policy;
pub mod sandbox;

pub use approver::{Approval, Approver, StdinApprover};
pub use gate::{gate_arc, Gate};
pub use modes::{parse_mode_command, resolve_dual_modes, ApprovalPolicy, ModePreset, SandboxMode};
pub use network::{NetworkMode, NetworkPolicy};
pub use policy::{policy_from_config, policy_from_config_dual, Decision, Policy, Rule};
pub use sandbox::Sandbox;
