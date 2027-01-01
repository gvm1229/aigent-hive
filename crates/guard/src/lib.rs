//! Keeps files from being destroyed while a host runs with every permission open.
//!
//! A command can destroy a file in more ways than any check can read, so this refuses the
//! plain ones, and notices at the end of a turn what happened all the same.

mod attribution;
mod command;
mod protected;

pub use attribution::{ai_attribution, credit};
pub use command::{Danger, Guarded, calls, danger, is_one_of};
pub use protected::{Fate, Protected, Vault, key_files, replace};
