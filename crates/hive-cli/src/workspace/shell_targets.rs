//! Paths a shell command (Claude Code `Bash` or `PowerShell`) would create (OV170-087).
//!
//! Rule 1 also covers files and folders a shell command makes directly under the home folder.
//! This reads the command text only; nothing runs. It recognizes common create forms: output
//! redirection, `touch`, `mkdir`, `New-Item`, `Set-Content`, `Out-File`, `tee`, copy and move
//! destinations, `git clone`, download output flags and archive destinations. Each segment's
//! directory follows earlier `cd`, `Set-Location` and `pushd` segments. A form it does not know
//! is allowed: the turn-end listing still reports the new item so the agent asks the user.

use std::path::{Path, PathBuf};

/// Every path the command would create, resolved against `cwd` and the `cd` segments before it.
pub(super) fn created_paths(command: &str, cwd: &Path, home: &Path) -> Vec<PathBuf> {
    // `None` after a `cd` to a folder this reader cannot resolve (for example `cd $TMPDIR`).
    let mut directory = Some(cwd.to_path_buf());
    let mut paths = Vec::new();
    for segment in segments(&without_here_documents(command)) {
        let tokens = words(&segment);
        // A word that starts inside quotes is never an operator: `git commit -m "> b"`.
        let operators: Vec<bool> = tokens.iter().map(|token| !token.quoted_start).collect();
        let words: Vec<String> = tokens.into_iter().map(|token| token.text).collect();
        let Some(first) = words.first() else {
            continue;
        };
        let verb = first.to_ascii_lowercase();
        if matches!(
            verb.as_str(),
            "cd" | "set-location" | "sl" | "pushd" | "chdir"
        ) {
            if let Some(target) = positional(&words[1..], &["-path", "-literalpath"]).first() {
                directory = resolve(directory.as_deref(), target, home);
            }
            continue;
        }
        for target in targets(&verb, &words, &operators) {
            if is_null_device(&target) {
                continue;
            }
            // An unknown location is not a folder under home: it is left out, not refused.
            if let Some(path) = resolve(directory.as_deref(), &target, home) {
                paths.push(path);
            }
        }
    }
    paths
}

fn targets(verb: &str, words: &[String], operators: &[bool]) -> Vec<String> {
    let mut found = redirections(words, operators);
    let arguments = &words[1..];
    match verb {
        "touch" | "mkdir" | "md" | "tee" => {
            found.extend(positional(arguments, &[]));
        }
        "new-item" | "ni" => {
            let names = named(arguments, &["-name"]);
            let mut bases = named(arguments, &["-path", "-literalpath"]);
            if bases.is_empty() {
                bases = positional(arguments, &["-name", "-itemtype", "-type", "-value"]);
            }
            match (bases.is_empty(), names.first()) {
                (true, Some(name)) => found.push(name.clone()),
                (false, Some(name)) => {
                    found.extend(bases.iter().map(|base| format!("{base}/{name}")));
                }
                (_, None) => found.extend(bases),
            }
        }
        "set-content" | "add-content" | "out-file" | "sc" | "ac" => {
            let mut paths = named(arguments, &["-path", "-filepath", "-literalpath"]);
            if paths.is_empty() {
                paths = positional(arguments, &["-value", "-encoding", "-inputobject"])
                    .into_iter()
                    .take(1)
                    .collect();
            }
            found.extend(paths);
        }
        "cp" | "copy" | "copy-item" | "cpi" | "mv" | "move" | "move-item" | "mi" | "rsync"
        | "robocopy" | "xcopy" => {
            let named_destination = named(arguments, &["-destination", "-t", "--target-directory"]);
            if named_destination.is_empty() {
                let mut positions = positional(arguments, &["-path", "-literalpath"]);
                if verb == "robocopy" && positions.len() >= 2 {
                    found.push(positions.swap_remove(1));
                } else if positions.len() >= 2 {
                    found.extend(positions.pop());
                }
            } else {
                found.extend(named_destination);
            }
        }
        "git" => {
            if arguments.first().is_some_and(|word| word == "clone") {
                let positions = positional(
                    &arguments[1..],
                    &["-b", "--branch", "--depth", "-o", "--origin"],
                );
                match positions.as_slice() {
                    [_, destination, ..] => found.push(destination.clone()),
                    [source] => found.extend(repository_folder(source)),
                    [] => {}
                }
            }
        }
        "curl" => found.extend(named(arguments, &["-o", "--output"])),
        "wget" => found.extend(named(arguments, &["-o", "--output-document"])),
        "invoke-webrequest" | "iwr" | "invoke-restmethod" | "irm" => {
            found.extend(named(arguments, &["-outfile"]));
        }
        "unzip" => found.extend(named(arguments, &["-d"])),
        "expand-archive" => found.extend(named(arguments, &["-destinationpath"])),
        _ => {}
    }
    found
}

/// `git clone <url>` without a folder makes the repository's last path segment.
fn repository_folder(source: &str) -> Option<String> {
    let trimmed = source.trim_end_matches(['/', '\\']);
    let last = trimmed.rsplit(['/', '\\', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_owned())
}

/// Targets after `>`, `>>`, `2>`, `&>` or `*>`, attached or as the next word.
fn redirections(words: &[String], operators: &[bool]) -> Vec<String> {
    let mut found = Vec::new();
    let mut index = 0;
    while index < words.len() {
        if !operators.get(index).copied().unwrap_or(true) {
            index += 1;
            continue;
        }
        let word = words[index].as_str();
        let operator_end = word
            .char_indices()
            .find(|(_, character)| {
                *character != '>'
                    && !character.is_ascii_digit()
                    && *character != '&'
                    && *character != '*'
            })
            .map_or(word.len(), |(position, _)| position);
        let operator = &word[..operator_end];
        if operator.contains('>') && !operator.contains(">&") {
            let rest = &word[operator_end..];
            if rest.is_empty() {
                if let Some(next) = words.get(index + 1) {
                    found.push(next.clone());
                    index += 1;
                }
            } else if !rest.starts_with('&') {
                found.push(rest.to_owned());
            }
        }
        index += 1;
    }
    found
}

/// Values of the named options (`-Path X`, `--output=X`), case-insensitive.
fn named(arguments: &[String], options: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        let lower = arguments[index].to_ascii_lowercase();
        if let Some((option, value)) = lower.split_once(['=', ':']) {
            if options.contains(&option) {
                let start = arguments[index].len() - value.len();
                found.push(unquote(&arguments[index][start..]));
            }
        } else if options.contains(&lower.as_str()) {
            if let Some(value) = arguments.get(index + 1) {
                found.push(value.clone());
                index += 1;
            }
        }
        index += 1;
    }
    found
}

/// Arguments that are not options, skipping the values of `value_options`.
fn positional(arguments: &[String], value_options: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut index = 0;
    while index < arguments.len() {
        let word = &arguments[index];
        if is_redirection(word) {
            let attached = !word
                .trim_start_matches(|c: char| {
                    c == '>' || c.is_ascii_digit() || c == '&' || c == '*'
                })
                .is_empty();
            index += if attached { 1 } else { 2 };
            continue;
        }
        if word.starts_with('-') && word.len() > 1 {
            if value_options.contains(&word.to_ascii_lowercase().as_str()) {
                index += 1;
            }
        } else {
            found.push(word.clone());
        }
        index += 1;
    }
    found
}

fn is_redirection(word: &str) -> bool {
    let operator: String = word
        .chars()
        .take_while(|c| *c == '>' || c.is_ascii_digit() || *c == '&' || *c == '*')
        .collect();
    operator.contains('>')
}

fn is_null_device(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "/dev/null" | "$null" | "nul" | "nul:" | "&1" | "&2"
    )
}

/// Expands `~`, `$HOME`, `${HOME}`, `$env:USERPROFILE`, `$env:HOME` and `%USERPROFILE%`, then
/// joins a relative path to `directory`. Returns `None` when the location is unknown: a variable
/// this reader does not expand (`$TMPDIR`, `${TMPDIR}`, `$env:TEMP`, `%TEMP%`), or a relative
/// path under an unknown `directory`. An unknown location is never a folder under home.
fn resolve(directory: Option<&Path>, target: &str, home: &Path) -> Option<PathBuf> {
    let home_text = home.to_string_lossy();
    let mut text = target.to_owned();
    for variable in [
        "${HOME}",
        "$HOME",
        "$env:USERPROFILE",
        "$env:HOME",
        "%USERPROFILE%",
        "%HOMEDRIVE%%HOMEPATH%",
    ] {
        if let Some(prefix) = text.get(..variable.len()) {
            // The name must end there: `$HOMEDIR/x` is not `$HOME`.
            let rest = &text[variable.len()..];
            let ends_name = rest.is_empty() || rest.starts_with(['/', '\\']);
            if prefix.eq_ignore_ascii_case(variable) && ends_name {
                text = format!("{home_text}{rest}");
                break;
            }
        }
    }
    if text == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return Some(home.join(rest));
    }
    // `$PWD` names the current folder, so it stays checked instead of becoming unknown.
    for variable in ["${PWD}", "$PWD", "%CD%"] {
        if let Some(prefix) = text.get(..variable.len()) {
            let rest = &text[variable.len()..];
            if prefix.eq_ignore_ascii_case(variable) && rest.is_empty() {
                return directory.map(Path::to_path_buf);
            }
            if prefix.eq_ignore_ascii_case(variable) && rest.starts_with(['/', '\\']) {
                return directory.map(|directory| directory.join(&rest[1..]));
            }
        }
    }
    if is_unexpanded_variable(&text) {
        return None;
    }
    let path = PathBuf::from(&text);
    if path.is_absolute() {
        Some(path)
    } else {
        directory.map(|directory| directory.join(path))
    }
}

/// `$NAME`, `${NAME}`, `$env:NAME` or `%NAME%` at the start of a path: a variable left unexpanded.
fn is_unexpanded_variable(text: &str) -> bool {
    text.starts_with('$') || (text.starts_with('%') && text[1..].contains('%'))
}

/// Splits on `&&`, `||`, `;`, `|` and new lines outside quotes.
fn segments(command: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut characters = command.chars().peekable();
    while let Some(character) = characters.next() {
        match (quote, character) {
            (Some(open), _) if character == open => {
                quote = None;
                current.push(character);
            }
            (None, '\'' | '"') => {
                quote = Some(character);
                current.push(character);
            }
            (None, ';' | '\n') => parts.push(std::mem::take(&mut current)),
            (None, '|') => {
                if characters.peek() == Some(&'|') {
                    characters.next();
                }
                parts.push(std::mem::take(&mut current));
            }
            (None, '&') if characters.peek() == Some(&'&') => {
                characters.next();
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(character),
        }
    }
    parts.push(current);
    parts
}

/// Words of one segment, with quotes removed.
struct Word {
    text: String,
    /// The first character came from inside quotes.
    quoted_start: bool,
}

fn words(segment: &str) -> Vec<Word> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    let mut quoted_start = false;
    for character in segment.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (None, '\'' | '"') => {
                if !started && current.is_empty() {
                    quoted_start = true;
                }
                quote = Some(character);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !current.is_empty() {
                    found.push(Word {
                        text: std::mem::take(&mut current),
                        quoted_start,
                    });
                    started = false;
                    quoted_start = false;
                }
            }
            _ => current.push(character),
        }
    }
    if started || !current.is_empty() {
        found.push(Word {
            text: current,
            quoted_start,
        });
    }
    found
}

/// Drops here-document bodies (`<<WORD`, `<<'WORD'`, `<<-WORD`) and PowerShell here-strings
/// (`@'` ... `'@`, `@"` ... `"@`), so their lines are never read as commands. The line that
/// opens them stays, so `cat > notes.md <<EOF` still names `notes.md`.
fn without_here_documents(command: &str) -> String {
    let mut kept = String::new();
    let mut pending: Vec<String> = Vec::new();
    let mut here_string: Option<&str> = None;
    for line in command.split('\n') {
        if let Some(end) = here_string {
            if line.trim_start().starts_with(end) {
                here_string = None;
            }
            continue;
        }
        if let Some(delimiter) = pending.first() {
            if line.trim() == delimiter {
                pending.remove(0);
            }
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
        pending = here_document_delimiters(line);
        let trimmed = line.trim_end();
        if trimmed.ends_with("@'") {
            here_string = Some("'@");
        } else if trimmed.ends_with("@\"") {
            here_string = Some("\"@");
        }
    }
    kept
}

/// Delimiters of the `<<` here-documents opened on one line, outside quotes.
fn here_document_delimiters(line: &str) -> Vec<String> {
    let characters: Vec<char> = line.chars().collect();
    let mut delimiters = Vec::new();
    let mut quote: Option<char> = None;
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        match quote {
            Some(open) if character == open => quote = None,
            None if character == '\'' || character == '"' => quote = Some(character),
            None if character == '<'
                && characters.get(index + 1) == Some(&'<')
                && characters.get(index + 2) != Some(&'<') =>
            {
                index += 2;
                if characters.get(index) == Some(&'-') {
                    index += 1;
                }
                while characters.get(index).is_some_and(|c| c.is_whitespace()) {
                    index += 1;
                }
                let mut word = String::new();
                while let Some(&c) = characters.get(index) {
                    if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '>' | '<' | ')') {
                        break;
                    }
                    if c != '\'' && c != '"' {
                        word.push(c);
                    }
                    index += 1;
                }
                if !word.is_empty() {
                    delimiters.push(word);
                }
                continue;
            }
            Some(_) | None => {}
        }
        index += 1;
    }
    delimiters
}

fn unquote(text: &str) -> String {
    text.trim_matches(['"', '\'']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::created_paths;
    use std::path::{Path, PathBuf};

    fn paths(command: &str) -> Vec<PathBuf> {
        created_paths(command, Path::new("/home/u"), Path::new("/home/u"))
    }

    #[test]
    fn recognizes_common_create_forms() {
        let home = Path::new("/home/u");
        for (command, expected) in [
            ("echo hi > notes.txt", "notes.txt"),
            ("echo hi >>log.txt", "log.txt"),
            ("touch a.md", "a.md"),
            ("mkdir -p project/src", "project/src"),
            ("New-Item -ItemType Directory -Path report", "report"),
            ("New-Item -Path . -Name plan.ps1 -ItemType File", "plan.ps1"),
            ("ni draft.md", "draft.md"),
            ("Set-Content -Path out.txt -Value x", "out.txt"),
            ("'x' | Out-File result.txt", "result.txt"),
            ("cp ~/Documents/a.md copy.md", "copy.md"),
            ("Copy-Item a.md -Destination $HOME/b.md", "b.md"),
            ("git clone https://example.com/team/tool.git", "tool"),
            (
                "git clone https://example.com/team/tool.git mytool",
                "mytool",
            ),
            ("curl -o page.html https://example.com", "page.html"),
            (
                "Invoke-WebRequest https://example.com -OutFile page.html",
                "page.html",
            ),
            ("Expand-Archive a.zip -DestinationPath unpacked", "unpacked"),
        ] {
            let found = paths(command);
            assert!(
                found
                    .iter()
                    .any(|path| path == &home.join(expected) || path.ends_with(expected)),
                "{command}: {found:?}"
            );
        }
    }

    #[test]
    fn quoted_operators_and_here_document_bodies_are_not_commands() {
        let none = Vec::<PathBuf>::new();
        assert_eq!(paths("git commit -m \"fix: a > b\""), none);
        assert_eq!(paths("git commit -m \"> b\""), none);
        assert_eq!(paths("echo 'x > y'"), none);
        assert_eq!(paths("echo '>y'"), none);
        assert_eq!(
            paths(
                "python - <<'EOF'
print(1 > 0)
EOF"
            ),
            none
        );
        assert_eq!(
            paths(
                "python - <<EOF
mkdir x
touch y
EOF
git status"
            ),
            none
        );
        assert_eq!(
            paths(
                "cat <<-END
	echo a > b
	END"
            ),
            none
        );
        assert_eq!(
            paths(
                "$s = @'
mkdir x > y
'@
Write-Output $s"
            ),
            none
        );
        assert_eq!(
            paths(
                "$s = @\"
New-Item z
\"@"
            ),
            none
        );
        assert_eq!(
            paths(
                "cat > notes.md <<EOF
hello > world
EOF"
            ),
            vec![PathBuf::from("/home/u/notes.md")]
        );
        assert_eq!(
            paths(
                "python - <<'EOF'
print(1)
EOF
mkdir after"
            ),
            vec![PathBuf::from("/home/u/after")]
        );
        assert_eq!(paths("cat <<< 'a > b'"), none);
    }

    #[test]
    fn follows_cd_and_ignores_reads_and_null_devices() {
        let found = paths("cd Documents && mkdir x");
        assert_eq!(found, vec![PathBuf::from("/home/u/Documents/x")]);
        assert_eq!(
            paths("ls -la; cat notes.md | grep x"),
            Vec::<PathBuf>::new()
        );
        assert_eq!(paths("cargo test 2>&1"), Vec::<PathBuf>::new());
        assert_eq!(paths("echo x > /dev/null"), Vec::<PathBuf>::new());
        assert_eq!(paths("Write-Output x > $null"), Vec::<PathBuf>::new());
        assert_eq!(paths("echo 'a > b.txt'"), Vec::<PathBuf>::new());
        assert_eq!(paths("git status"), Vec::<PathBuf>::new());
    }

    #[test]
    fn temp_variables_are_unknown_locations_not_home_folders() {
        // macOS and Linux shape: `$TMPDIR` is `/var/folders/...`, outside the home folder.
        let none = Vec::<PathBuf>::new();
        for command in [
            "echo hi > \"$TMPDIR/hive-check.txt\"",
            "echo hi > $TMPDIR/hive-check.txt",
            "echo hi > ${TMPDIR}/hive-check.txt",
            "mkdir -p ${TMP}/build",
            "cp a.md \"$TEMP/a.md\"",
            "touch $TMPDIR",
            "cd $TMPDIR && mkdir x",
        ] {
            assert_eq!(paths(command), none, "{command}");
        }
        // Absolute paths after an unknown `cd` are still checked. `/home/u/x` is absolute only on
        // Unix; on Windows it has no drive, so it stays relative to the unknown folder.
        #[cfg(not(windows))]
        assert_eq!(
            paths("cd $TMPDIR && touch /home/u/x"),
            vec![PathBuf::from("/home/u/x")]
        );
    }

    #[test]
    fn temp_variables_are_unknown_in_windows_shapes() {
        // Windows shape: home `C:\Users\u`; PowerShell and cmd temp variables are unknown.
        let home = Path::new("C:\\Users\\u");
        let windows = |command: &str| created_paths(command, home, home);
        for command in [
            "Set-Content -Path $env:TEMP\\check.txt -Value x",
            "Set-Content -Path $env:TMP\\check.txt -Value x",
            "echo x > %TEMP%\\check.txt",
            "echo x > %TMP%\\check.txt",
            "New-Item -ItemType Directory -Path $env:TEMP\\build",
            "cd $env:TEMP; New-Item check.txt",
        ] {
            assert_eq!(windows(command), Vec::<PathBuf>::new(), "{command}");
        }
        // A home variable still resolves under home and is still refused by the caller.
        for command in [
            "Set-Content -Path $env:USERPROFILE\\newthing -Value x",
            "echo x > %USERPROFILE%\\newthing",
            "echo x > $HOME\\newthing",
        ] {
            let found = windows(command);
            assert!(
                found
                    .iter()
                    .any(|path| path.to_string_lossy().ends_with("\\u\\newthing")),
                "{command}: {found:?}"
            );
        }
    }

    #[test]
    fn home_variable_name_must_end_at_a_separator() {
        // `$HOMEDIR` is an unknown variable, not `$HOME` followed by `DIR`.
        assert_eq!(paths("touch $HOMEDIR/x"), Vec::<PathBuf>::new());
        for command in [
            "touch $HOME/x",
            "touch ${HOME}/x",
            "touch ~/x",
            "touch $PWD/x",
            "touch \"${PWD}/x\"",
        ] {
            assert_eq!(
                paths(command),
                vec![PathBuf::from("/home/u/x")],
                "{command}"
            );
        }
    }
}
