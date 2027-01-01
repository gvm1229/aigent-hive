//! Saving and finding facts, shown in words.

use std::env;
use std::path::Path;

use hive_knowledge::{Fact, Knowledge, New, today};

use crate::{args, hive_home, now, setup};

/// How many facts a search shows.
const FOUND: usize = 10;

pub fn run(command: args::Knowledge) -> Result<(), String> {
    if let args::Knowledge::Convert { projects } = command {
        return setup::convert(projects.as_deref());
    }
    let store = open(&env::current_dir().map_err(|e| e.to_string())?)?;
    let today = today(now());
    match command {
        args::Knowledge::Add { key, text, names, until, global, confidential, not_personal } => {
            let new = New {
                key: key.clone(),
                text,
                names,
                until,
                everywhere: global,
                confidential,
                not_personal,
            };
            let added = store.add(new, &today)?;
            println!("Saved {key}.");
            if let Some(old) = added.replaced {
                println!("It replaced: {old}");
            }
            if !added.similar.is_empty() {
                println!("These say nearly the same. If one is now wrong or double, remove it:");
                show(&added.similar);
            }
        }
        args::Knowledge::Search { words } => {
            show(&store.search(&words.join(" "), FOUND, &today)?);
        }
        args::Knowledge::List => show(&store.facts(&today)?),
        args::Knowledge::Convert { .. } => {}
        args::Knowledge::Remove { key } => println!("Removed: {}", store.remove(&key)?),
    }
    Ok(())
}

/// The facts of the project that `folder` belongs to.
pub fn open(folder: &Path) -> Result<Knowledge, String> {
    let root = hive_core::project_root(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(Knowledge::new(&hive_home()?, hive_core::project_names(&root)))
}

fn show(facts: &[Fact]) {
    for Fact { key, text, until, .. } in facts {
        let until = until.as_ref().map(|day| format!(" (until {day})")).unwrap_or_default();
        println!("{key}{until}: {text}");
    }
}
