//! Hosts as data. Each manifest says where a host keeps its hooks and how they talk.
//! Nothing outside this crate depends on which host it is.

mod config;
mod manifest;
mod module;
mod sandbox;
mod usage;

pub use config::{has_other_status_line, install, uninstall, verify};
pub use manifest::{Event, Host, Memory, Request, Source, Text, Tool, all, find};
pub use module::Module;
pub use usage::Window;
