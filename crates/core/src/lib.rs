//! `DTCloud Code Agent` core: Provider/Tool traits, Session, Agent, and type definitions.

pub mod agent;
pub mod agent_utils;
pub mod auth;
pub mod bg_session;
pub mod builtin_skills;
pub mod compaction;
pub mod coordinator;
pub mod distill;
pub mod dtcloud;
pub mod error;
pub mod git_workflow;
pub mod goal;
pub mod goal_judge;
pub mod hook;
pub mod json_repair;
pub mod loop_guard;

pub mod message;
pub mod network;
pub mod plan;
pub mod plugin_install;
pub mod project_instructions;
pub mod provider;
pub mod provider_presets;
pub mod remote;
pub mod runaway;
pub mod sandbox;
pub mod session;
pub mod session_store;
pub mod session_title;
pub mod skills;
pub mod slash_command;
pub mod tool;
pub mod truncate;
pub mod vision;
pub mod worktree;
