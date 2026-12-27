//! Upgrade contract helpers in the new program ([upgrade contract](../../../docs/architecture/upgrade-contract.md)).
pub(crate) mod earlier_lock;
pub(crate) mod first_run;
pub(crate) mod old_formats;

/// OV170-089 3.4 and reviewer decision d: the exact rescue command every agent-facing text
/// names, `--confirm` included (a non-interactive update refuses without it).
pub(crate) const RESCUE_COMMAND: &str = "npx -y aigent-hive@latest update --confirm";
#[cfg(test)]
mod handoff_forms;
#[cfg(test)]
mod migration_chain;
#[cfg(test)]
mod schema_corpus;
