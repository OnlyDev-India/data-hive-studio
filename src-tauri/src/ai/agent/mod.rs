//! Installed agents in the app wide chat (spec 0029). Each agent runs as a
//! child process in its structured mode through a driver, with its own
//! tools switched off: it reaches the database only through DH Studio's
//! MCP server, so every read stays read only and every write waits for the
//! write card.

pub(crate) mod claude_home;
pub mod driver;
pub mod drivers;
pub(crate) mod process;
pub mod workspace;
