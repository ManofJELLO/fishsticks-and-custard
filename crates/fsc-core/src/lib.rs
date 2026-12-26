//! Shared pieces used by the `fscd` daemon/UI and the `fsc` control CLI.

pub mod agent;
pub mod commands;
pub mod config;
pub mod conversations;
pub mod ipc;
pub mod keys;
pub mod lang;
pub mod memory;
pub mod model_hashes;
pub mod models;
pub mod own_env;
pub mod paths;
pub mod perf;
pub mod permission;
pub mod phase;
pub mod remarks;
pub mod spawn;
pub mod system;
pub mod timings;
pub mod turn_words;
pub mod ui_text;
pub mod update;
pub mod voices;

pub use phase::Phase;
