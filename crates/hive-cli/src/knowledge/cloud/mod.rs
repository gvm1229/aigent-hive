//! Optional cloud copy of Hive knowledge: connections and stored sign-in data (OV170-273).
//!
//! `store` is the one boundary every provider implements and the loops that use it.
//! `supabase` talks to one Supabase project; `credential` keeps its key in the operating
//! system's own store. Deciding and applying changes stays in `hive_wiki`.
//!
//! No command reaches this module yet. The connect command (OV170-274) calls it.
#![cfg_attr(not(test), allow(dead_code))]

mod cost;
mod credential;
mod store;
mod supabase;
