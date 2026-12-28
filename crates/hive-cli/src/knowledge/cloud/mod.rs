//! Optional cloud copy of Hive knowledge: connections and stored sign-in data (OV170-273,
//! OV170-278, OV170-285).
//!
//! `store` is the one boundary every provider implements and the loops that use it.
//! `supabase` talks to one Supabase project over HTTPS and `neon` to one Neon project over the
//! Postgres protocol; both call the same functions with the JSON in `wire`. `mongodb` sends that
//! JSON to a separate program, which `mongodb_program` downloads and checks, and `mongodb_access`
//! handles the list of internet addresses Atlas lets in. `credential` keeps
//! the key or password in the operating system's own store. Deciding and applying changes stays
//! in `hive_wiki`.
//!
//! `command` is the entry of `hive knowledge cloud` (OV170-274): `connect` walks through the
//! steps, `sync_run` does one synchronization, `job` holds what both share, `record` what this
//! computer remembers, `official_cli` runs the services' own programs and `world` is all of
//! that behind one trait for the tests. `auto` starts a sync without a command and keeps what the
//! user should hear about it, and `questions` asks about changes only the user can settle
//! (OV170-275).
//!
//! `join` finds the copy of another computer, `computers` shows, adds and removes the computers
//! that share it, and `local_only` asks about knowledge the others do not have (OV170-281).
//! `settings` shares the settings that follow the user, after the user agreed (OV170-283).

mod auto;
mod command;
mod computers;
mod connect;
mod cost;
mod credential;
mod job;
mod join;
mod local_only;
mod mongodb;
mod mongodb_access;
mod mongodb_program;
mod neon;
mod official_cli;
mod questions;
mod record;
mod settings;
mod store;
mod supabase;
mod sync_run;
mod wire;
mod world;

pub(crate) use auto::{after_write, session_start};
pub(crate) use command::{
    compare_again, copy_possible, human, join_answer, pending_join, published_claims, run,
    run_join, save_join_answer, setting_shared, setup_offer,
};
pub(crate) use cost::CloudProvider;
pub(crate) use record::JoinAnswer;

#[cfg(test)]
mod auto_tests;
#[cfg(test)]
mod command_tests;
