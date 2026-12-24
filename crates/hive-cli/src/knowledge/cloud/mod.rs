//! Optional cloud knowledge sync.

// The connect and sync commands (OV170-273, OV170-274) call this; its tests cover it here.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod cost;
