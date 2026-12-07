//! The agent drivers of spec 0029, one folder per protocol. Each folder
//! pins its agent's launch and lockdown switches in `launch.rs`.

pub mod acp;
pub mod claude;
pub mod codex;
