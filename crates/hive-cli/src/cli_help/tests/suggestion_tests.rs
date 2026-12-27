//! OV170-390: a command that `hive doctor`, `hive project sync|list|repair` or `hive storage`
//! tells someone to run is accepted by its real parser exactly as printed.
//!
//! The test reads every text literal of the sources below. A command stands in backticks, or
//! ends a line that begins with it or that names it after a colon. Each `{value}` becomes a
//! path with a space, so a path without quotes fails too.
use super::*;

/// The sources whose texts those commands print.
const PRINTED_BY: &[&str] = &[
    "cleanup",
    "cleanup.rs",
    "disk_space.rs",
    "host_update.rs",
    "knowledge/left_out.rs",
    "project_catalog.rs",
    "project_catalog",
    "project_upgrade",
    "project_upgrade.rs",
    "storage.rs",
    "user_install/pending_host.rs",
    "user_install/record_recovery.rs",
    "user_install/user_edits/repair.rs",
];
/// Marks the place of a `{value}` until the option before it is known.
const VALUE: char = '\u{1}';

/// Every string literal outside comments, with its escapes resolved.
fn literals(source: &str) -> Vec<String> {
    let characters: Vec<char> = source.chars().collect();
    let at = |index: usize| characters.get(index).copied().unwrap_or('\0');
    let mut found = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        match at(index) {
            '/' if at(index + 1) == '/' => {
                while index < characters.len() && at(index) != '\n' {
                    index += 1;
                }
            }
            // A quote or an escape as one character: '"' and '\\'.
            '\'' if at(index + 1) == '\\' => index += 4,
            '\'' if at(index + 2) == '\'' => index += 3,
            '"' => {
                let raw = index > 0 && matches!(at(index - 1), 'r' | '#');
                index += 1;
                let mut text = String::new();
                while index < characters.len() && at(index) != '"' {
                    if at(index) != '\\' || raw {
                        text.push(at(index));
                        index += 1;
                        continue;
                    }
                    index += 1;
                    match at(index) {
                        'n' => text.push('\n'),
                        '\n' => {
                            while at(index + 1).is_whitespace() {
                                index += 1;
                            }
                        }
                        other => text.push(other),
                    }
                    index += 1;
                }
                index += 1;
                found.push(text);
            }
            _ => index += 1,
        }
    }
    found
}

/// `{value}` as [`VALUE`]. One right behind a word adds nothing: it is an optional ending.
fn fill(text: &str) -> String {
    let mut filled = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        filled.push_str(&rest[..open]);
        let inside = &rest[open + 1..];
        let name = inside.split('}').next().unwrap_or_default();
        if inside.len() == name.len() || name.contains(['"', '{', ' ']) {
            filled.push('{');
            rest = inside;
            continue;
        }
        if !filled.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '"' || c == VALUE)
            || filled.ends_with("--target \"")
            || filled.ends_with(" \"")
        {
            filled.push(VALUE);
        }
        rest = &inside[name.len() + 1..];
    }
    filled + rest
}

/// The commands `text` tells someone to run, and those that stand in the prose unmarked.
fn commands(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut marked, mut loose) = (Vec::new(), Vec::new());
    for line in text.lines() {
        for (index, part) in line.split('`').enumerate() {
            for (start, _) in part.match_indices("hive ") {
                let before = &part[..start];
                let word = part[start + 5..]
                    .split(|c: char| !(c.is_ascii_lowercase() || c == '-'))
                    .next()
                    .unwrap_or_default();
                if before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '/'))
                    || find(word).is_none()
                {
                    continue;
                }
                let command = part[start..].trim_end().to_owned();
                let ends_line =
                    !line.contains('`') && (before.trim().is_empty() || before.ends_with(": "));
                if (index % 2 == 1 && before.is_empty()) || ends_line {
                    marked.push(command);
                } else {
                    loose.push(command);
                }
            }
        }
    }
    (marked, loose)
}

/// Words as a shell splits them; `<two words>` is one placeholder and `<a|b>` means `a`.
fn words(command: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let (mut current, mut quoted, mut angle, mut open) = (String::new(), false, false, false);
    for character in command.chars() {
        match character {
            '"' => (quoted, open) = (!quoted, true),
            ' ' if !quoted && !angle => {
                if open || !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
                open = false;
            }
            _ => {
                angle = (angle || character == '<') && character != '>';
                current.push(character);
            }
        }
    }
    if open || !current.is_empty() {
        words.push(current);
    }
    let root = if cfg!(windows) { "C:/" } else { "/" };
    let mut filled: Vec<String> = Vec::new();
    for word in words {
        let option = filled.last().map_or("", String::as_str);
        let known = match option {
            "--host" | "--hosts" => Some("claude".to_owned()),
            "--approve-protected" => Some(format!("sha256:{}", "0".repeat(64))),
            "--plan-item" => Some("OV170-390".to_owned()),
            _ => None,
        };
        let choice = word
            .strip_prefix('<')
            .and_then(|word| word.strip_suffix('>'))
            .and_then(|word| word.split_once('|'))
            .map(|(first, _)| first.to_owned());
        let place = word.contains(VALUE) || word.starts_with('<');
        filled.push(match (place, known, choice) {
            (false, ..) => word,
            (true, Some(known), _) => known,
            (true, None, Some(choice)) => choice,
            // A user root must be absolute, and an unquoted path must not survive the split.
            (true, None, None) => format!("{root}{}", word.replace(VALUE, "my project")),
        });
    }
    // An unquoted `{value}` would reach the shell as two words.
    filled
}

/// What the real parser says to a printed command. Nothing runs.
fn refusal(command: &str) -> Option<String> {
    if command
        .split(' ')
        .any(|word| word.contains(VALUE) && !word.contains('"') && takes_path(command, word))
    {
        return Some("a path without quotes".to_owned());
    }
    let words = words(command);
    let rest = &words[2..];
    let checked = match (words[1].as_str(), rest.first().map(String::as_str)) {
        ("doctor", None) => Ok(()),
        ("project", _) => crate::project_upgrade::check_arguments(rest),
        ("index" | "knowledge", _) => crate::knowledge::check_arguments(&words[1], rest),
        ("storage", _) => crate::storage::check_arguments(rest, false),
        ("prune", _) => crate::storage::check_arguments(rest, true),
        ("migration", _) => crate::migration::check_arguments(rest),
        ("host", _) => crate::host_update::check_arguments(rest),
        ("install", _) => crate::user_install::check_arguments(rest),
        ("update", Some("repair")) if rest.iter().any(|word| word == "--help") => Ok(()),
        ("update", Some("repair")) => {
            crate::user_install::user_edits::repair::check_arguments(&rest[1..])
        }
        ("update", Some("--check")) => crate::update_discovery::check_arguments(rest),
        ("update", _) => crate::update_activation::check_arguments(rest),
        // These parsers start work while they read. Their options are checked by name only.
        ("setup" | "usage", _) => find(&words[1]).map_or(Ok(()), |entry| {
            rest.iter()
                .filter(|word| word.starts_with("--") && !entry.options.contains(&word.as_str()))
                .map(|word| Err(format!("unknown option {word}")))
                .next()
                .unwrap_or(Ok(()))
        }),
        (other, _) => Err(format!("add the parser of hive {other} to this test")),
    };
    checked.err()
}

/// Whether the unquoted `word` is the value of an option that takes a folder or file.
fn takes_path(command: &str, word: &str) -> bool {
    let words: Vec<&str> = command.split(' ').collect();
    words.windows(2).any(|pair| {
        pair[1] == word && matches!(pair[0], "--target" | "--user-root" | "--path" | "--scan")
    })
}

/// The code of a file before its own test module.
fn product_part(text: &str) -> &str {
    text.find("#[cfg(test)]\nmod tests")
        .map_or(text, |end| &text[..end])
}

#[test]
fn every_printed_command_is_accepted_as_printed() {
    let root = source_root();
    let mut files = Vec::new();
    for path in PRINTED_BY {
        rust_files(&root.join(path), &mut files);
    }
    files.retain(|file| !file.components().any(|part| part.as_os_str() == "tests"));
    files.retain(|file| !file.to_string_lossy().contains("tests.rs"));
    let mut wrong = Vec::new();
    let mut seen = 0;
    for file in files {
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("\r\n", "\n");
        let name = file.strip_prefix(&root).unwrap().display();
        // A usage text shows the syntax, not one command.
        for literal in literals(product_part(&text))
            .into_iter()
            .filter(|literal| !literal.contains("[--"))
        {
            let (marked, loose) = commands(&fill(&literal));
            for command in marked {
                // `sync.rs` fills in the action itself; its own test covers the result.
                if command.starts_with(&format!("hive project {VALUE}")) {
                    continue;
                }
                seen += 1;
                if let Some(why) = refusal(&command) {
                    wrong.push(format!("{name}: {command:?}: {why}"));
                }
            }
            wrong.extend(
                loose
                    .into_iter()
                    .map(|command| format!("{name}: not in backticks: {command:?}")),
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(seen > 30, "only {seen} commands were found");
}

#[test]
fn a_command_without_a_required_option_or_with_a_bare_path_is_refused() {
    let one = |text: &str| commands(&fill(text)).0.remove(0);
    for wrong in [
        "then run `hive index rebuild`.",
        "run `hive project sync`",
        "run `hive project upgrade --target \"{}\"`",
        "run `hive project repair --target {path}`",
        "record it with `hive knowledge remember`",
        "`hive storage worktree register` records it",
        "`hive storage scratch close` marks it closed",
        "next: hive project upgrade --recover",
    ] {
        assert!(refusal(&one(wrong)).is_some(), "{wrong}");
    }
    for right in [
        "then run `hive index rebuild --user-root \"{}\"`.",
        "run `hive project sync --target \"{}\"{mode}`",
        "next: hive project repair --target \"{}\"",
        "`hive update repair{}`",
        "`hive storage scratch close --plan-item {0}` marks it closed",
    ] {
        assert_eq!(refusal(&one(right)), None, "{right}");
    }
    assert_eq!(commands("run hive project sync first").1.len(), 1);
}

/// The step `hive doctor` prints for a user's note names this user's folder, and both commands
/// in it are accepted.
#[test]
fn the_doctor_step_for_a_left_out_note_runs_as_printed() {
    let home = Path::new("C:/Users/my name");
    let report = crate::knowledge::left_out::report(&[], Some(home));
    let next = report["next"].as_str().unwrap();
    let (marked, loose) = commands(next);
    assert!(loose.is_empty(), "{next}");
    assert_eq!(marked.len(), 2, "{next}");
    for command in marked {
        assert!(
            command.contains("--user-root \"C:/Users/my name\""),
            "{command}"
        );
        assert_eq!(refusal(&command), None, "{command}");
    }
}
