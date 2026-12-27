//! Whether a shell command only reads (OV170-398).
//!
//! The start hook refuses a subagent's command that holds the words of the permit command. File
//! names and texts hold them too, such as `cat crates/hive-cli/src/session/slot_permit.rs`. This
//! module lets such a command through only when every part of it is a known reader with plain
//! arguments. Whatever it cannot judge counts as running the command.

/// Readers that run no other program, write no file and judge no argument as code.
const READERS: &[&str] = &[
    "basename",
    "cat",
    "cd",
    "cut",
    "diff",
    "dirname",
    "echo",
    "egrep",
    "fgrep",
    "grep",
    "head",
    "ls",
    "nl",
    "pwd",
    "realpath",
    "stat",
    "tail",
    "tr",
    "wc",
    // PowerShell.
    "dir",
    "gc",
    "gci",
    "get-childitem",
    "get-content",
    "measure-object",
    "select-object",
    "select-string",
    "sls",
    "type",
];
const GIT_READERS: &[&str] = &[
    "add", "blame", "diff", "grep", "log", "ls-files", "show", "status",
];
/// The tests of `find` that only choose files. `-exec`, `-delete` and `-fprint` are not here.
const FIND_TESTS: &[&str] = &[
    "-a",
    "-iname",
    "-ipath",
    "-maxdepth",
    "-mindepth",
    "-mtime",
    "-name",
    "-newer",
    "-not",
    "-o",
    "-path",
    "-print",
    "-size",
    "-type",
];

/// Whether every command in the text is a known reader. `false` also when it is unclear.
pub(super) fn only_reads(text: &str, powershell: bool) -> bool {
    split(text, powershell).is_some_and(|commands| commands.iter().all(|words| reads(words)))
}

fn reads(words: &[String]) -> bool {
    let Some((program, arguments)) = words.split_first() else {
        return true;
    };
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let first = arguments.first().copied().unwrap_or_default();
    match program.to_ascii_lowercase().as_str() {
        "git" => reads_git(&arguments),
        "rg" => !has_long(&arguments, &["pre", "hostname-bin"]),
        "find" => arguments
            .iter()
            .all(|word| !word.starts_with('-') || FIND_TESTS.contains(word)),
        // `sed` can run and write files, so only printing lines by number passes.
        "sed" => {
            first == "-n"
                && arguments.get(1).is_some_and(|script| prints_lines(script))
                && arguments[2..].iter().all(|word| !word.starts_with('-'))
        }
        "sort" | "uniq" => arguments.iter().all(|word| {
            word.strip_prefix('-').is_some_and(|flags| {
                !flags.is_empty() && flags.chars().all(|flag| "cnru".contains(flag))
            })
        }),
        "cargo" => {
            first == "test"
                && !has_long(&arguments, &["config"])
                && !arguments.iter().any(|word| word.starts_with("-Z"))
        }
        "hive" | "hive.exe" => matches!(
            arguments.as_slice(),
            ["knowledge", "retrieve", ..] | ["source-wiki", "query", ..]
        ),
        name => READERS.contains(&name),
    }
}

fn reads_git(arguments: &[&str]) -> bool {
    let rest = match arguments {
        ["-C", _, rest @ ..] => rest,
        [option, rest @ ..] if option.strip_prefix("--") == Some("no-pager") => rest,
        rest => rest,
    };
    // `-O` and the long options start a pager or an outside program, or write a file.
    let outside = [
        "output",
        "open-files-in-pager",
        "ext-diff",
        "textconv",
        "edit",
    ];
    rest.first().is_some_and(|name| GIT_READERS.contains(name))
        && !has_long(rest, &outside)
        && !rest
            .iter()
            .any(|word| word.starts_with('-') && !word.starts_with("--") && word.contains('O'))
}

/// Whether a word may be one of these long options, shortened or with a value.
fn has_long(arguments: &[&str], names: &[&str]) -> bool {
    arguments
        .iter()
        .filter_map(|word| word.strip_prefix("--"))
        .map(|word| word.split('=').next().unwrap_or_default())
        .any(|word| {
            !word.is_empty()
                && names
                    .iter()
                    .any(|name| name.starts_with(word) || word.starts_with(name))
        })
}

/// `12p` or `1,80p`.
fn prints_lines(script: &str) -> bool {
    script.strip_suffix('p').is_some_and(|range| {
        range.split(',').count() <= 2
            && range
                .split(',')
                .all(|line| !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

/// The words of each command, or `None` when the text holds anything beyond plain words, quotes
/// without substitution, `|`, `||`, `&&`, `;`, line breaks and output thrown away. Bash, zsh and
/// `PowerShell` must agree on every text that passes, except for the backslash.
fn split(text: &str, powershell: bool) -> Option<Vec<Vec<String>>> {
    let mut commands = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        match letter {
            ' ' | '\t' => commands.last_mut()?.extend(word.take()),
            '\n' | ';' | '|' => {
                commands.last_mut()?.extend(word.take());
                commands.push(Vec::new());
            }
            '&' => {
                rest = rest.strip_prefix('&')?;
                commands.last_mut()?.extend(word.take());
                commands.push(Vec::new());
            }
            '>' => rest = thrown_away(rest)?,
            '\'' | '"' => {
                let (quoted, after) = rest.split_once(letter)?;
                if !plain_quote(quoted, letter, powershell) {
                    return None;
                }
                word.get_or_insert_default().push_str(quoted);
                rest = after;
            }
            // A pattern in front could become an option.
            '*' | '?' | '[' if word.is_none() => return None,
            '\\' if powershell => word.get_or_insert_default().push(letter),
            '@' if powershell => return None,
            _ if letter.is_alphanumeric() || "-_./:,=+@%^~*?[]".contains(letter) => {
                word.get_or_insert_default().push(letter);
            }
            _ => return None,
        }
    }
    commands.last_mut()?.extend(word);
    Some(commands)
}

/// What follows `>` when it goes to `/dev/null` or to the other output.
fn thrown_away(rest: &str) -> Option<&str> {
    let after = rest
        .strip_prefix("&1")
        .or_else(|| rest.strip_prefix("&2"))
        .or_else(|| rest.trim_start_matches(' ').strip_prefix("/dev/null"))?;
    (after.is_empty() || after.starts_with([' ', '\n', ';', '|'])).then_some(after)
}

/// Whether the text between two quotes means itself in every shell.
fn plain_quote(quoted: &str, quote: char, powershell: bool) -> bool {
    // PowerShell also ends a text at a curly quote. It hands an inner `"` or a last `\` to a
    // program in a way that can split one argument into two.
    let ends_elsewhere = |letter: char| {
        ('\u{2018}'..='\u{201f}').contains(&letter)
            || (letter.is_control() && !matches!(letter, '\n' | '\t'))
            || (powershell && letter == '"')
            || (quote == '"' && matches!(letter, '$' | '`'))
    };
    !quoted.contains(ends_elsewhere)
        && !quoted.ends_with('\\')
        && !(quote == '"' && (quoted.contains("\\\\") || quoted.contains("\\\n")))
}
