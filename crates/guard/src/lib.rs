//! Keeps files from being destroyed while a host runs with every permission open.
//!
//! A command can destroy a file in more ways than any check can read, so this refuses the
//! plain ones, and notices at the end of a turn what happened all the same.

mod command;
mod protected;

pub use command::{Danger, danger, is_one_of};
pub use protected::{Fate, Protected, key_files};
