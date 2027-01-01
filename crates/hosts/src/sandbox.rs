use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::Host;

impl Host {
    /// The file that decides where this host's agents may write, if a sandbox limits them.
    pub fn sandbox_file(&self, folder: &Path) -> Option<PathBuf> {
        self.sandbox.as_ref().map(|sandbox| folder.join(&sandbox.file))
    }

    /// Checks that `text`, the host's sandbox file, lets an agent write to `folder`. The error
    /// names the setting to add. Hive does not add it: opening a sandbox is the user's decision.
    pub fn may_write(&self, text: &str, folder: &Path) -> Result<(), String> {
        let Some(sandbox) = &self.sandbox else { return Ok(()) };
        let file: Table = toml::from_str(text).map_err(|e| e.to_string())?;
        if file.get(&sandbox.mode).and_then(Value::as_str) == Some(&sandbox.open_mode) {
            return Ok(());
        }
        let listed = file.get(&sandbox.table).and_then(|table| table.get(&sandbox.folders));
        let mut listed = listed.and_then(Value::as_array).into_iter().flatten();
        if listed.any(|root| root.as_str().is_some_and(|root| folder.starts_with(root))) {
            return Ok(());
        }
        Err(format!(
            "agents cannot save to Hive, because the sandbox blocks it. To allow only that \
             folder, add it to `{}` under `[{}]`: '{}'",
            sandbox.folders,
            sandbox.table,
            folder.display()
        ))
    }
}
