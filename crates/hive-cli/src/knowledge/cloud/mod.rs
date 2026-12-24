//! Optional cloud copy of Hive knowledge: connections and stored sign-in data (OV170-273,
//! OV170-278).
//!
//! `store` is the one boundary every provider implements and the loops that use it.
//! `supabase` talks to one Supabase project over HTTPS and `neon` to one Neon project over the
//! Postgres protocol; both call the same functions with the JSON in `wire`. `credential` keeps
//! the key or password in the operating system's own store. Deciding and applying changes stays
//! in `hive_wiki`.
//!
//! No command reaches this module yet. The connect command (OV170-274) calls it.
#![cfg_attr(not(test), allow(dead_code))]

mod cost;
mod credential;
mod neon;
mod store;
mod supabase;
mod wire;
