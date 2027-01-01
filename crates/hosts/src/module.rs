use serde::Deserialize;

/// Code that runs inside a host and shows more than hooks can. Hive works without it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    /// Which of the built-in ones.
    name: String,
    /// Its folder beside the skills.
    pub folder: String,
}

macro_rules! files {
    ($name:literal: $($path:literal),* $(,)?) => {
        ($name, &[$(($path, include_str!(concat!("../", $name, "/", $path)))),*])
    };
}

type Files = &'static [(&'static str, &'static str)];

/// The one file of each that says what it is comes first.
const MODULES: [(&str, Files); 1] = [files!(
    "claude-module": ".claude-plugin/plugin.json", "hooks/hooks.json", "hooks/register.js",
    "types/index.d.ts",
)];

impl Module {
    /// Its files, with the paths of this computer in them.
    pub fn files(&self, program: &str, hive: &str) -> Vec<(&'static str, String)> {
        let quoted = |path: &str| path.replace('\\', "/").replace('\'', "\\'");
        let (_, files) =
            MODULES.iter().find(|(name, _)| *name == self.name).expect("built-in module");
        let fill = |text: &str| {
            text.replace("$PROGRAM", &quoted(program)).replace("$FOLDER", &quoted(hive))
        };
        files.iter().map(|(path, text)| (*path, fill(text))).collect()
    }
}
