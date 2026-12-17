//! Locally saved connection profiles (desktop only; the web page keeps its own
//! saved connections in the browser).
//!
//! Metadata (host, port, user, database, kind, …) lives in a plain JSON file
//! in the app-data dir. Passwords and SSH secrets live in the encrypted
//! `secret_store`, joined to the metadata by connection name.
//!
//! The file and the secret store are keyed by display `name`, matching how
//! the frontend keys `savedLocal` (see `src/shared/store/store.ts`); renames
//! move the secret record inside `update_local_connection`. Each entry also
//! carries a permanent `id` (spec 0032) that renames keep, which is what a
//! connection's tabs, layouts and history are filed under.

mod model;
mod ops;

pub use model::*;
pub use ops::*;
