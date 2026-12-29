use super::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

mod suggestion_tests;

const NONE: [&str; 0] = [];

fn top() -> Vec<&'static str> {
    top_level_candidates()
}

fn options_of(name: &str) -> Vec<&'static str> {
    let mut options = find(name).unwrap().options.to_vec();
    options.extend(["--help", "--output"]);
    options
}

#[test]
fn close_typos_get_real_candidates() {
    assert_eq!(suggest("instal", &top()), ["install"]);
    assert_eq!(suggest("knowlege", &top())[0], "knowledge");
    assert_eq!(suggest("stup", &top())[0], "setup");
    assert_eq!(suggest("help", &top()), ["--help"]);
    assert_eq!(suggest("know", &top()), ["knowledge"]);
    assert_eq!(suggest("--dryrun", &options_of("install")), ["--dry-run"]);
    assert_eq!(suggest("--hots", &options_of("install"))[0], "--host");
    assert_eq!(
        suggest("retreive", find("knowledge").unwrap().subcommands),
        ["retrieve"]
    );
    assert_eq!(
        suggest("upgade", find("project").unwrap().subcommands),
        ["upgrade"]
    );
}

#[test]
fn nothing_close_means_no_suggestion() {
    assert_eq!(suggest("xyzzy", &top()), NONE);
    assert_eq!(suggest("unknown-action", &top()), NONE);
    assert_eq!(suggest("--flags", &options_of("install")), NONE);
    assert_eq!(suggest("", &top()), NONE);
    // Four typed letters allow two edits, not three.
    assert_eq!(suggest("abcd", &["abxy", "axyz"]), ["abxy"]);
    // Three typed letters allow one edit.
    assert_eq!(suggest("abc", &["axy"]), NONE);
    assert_eq!(suggest("abc", &["abx"]), ["abx"]);
    // A single letter is not a useful prefix.
    assert_eq!(suggest("k", &top()), NONE);
}

#[test]
fn at_most_three_candidates_closest_first() {
    let found = suggest("re", &top());
    assert!(
        !found.is_empty() && found.len() <= MAX_SUGGESTIONS,
        "{found:?}"
    );
    assert!(found.iter().all(|name| name.starts_with("re")), "{found:?}");
    assert_eq!(
        suggest("instal", &["install", "instal1", "instals", "insta"]).len(),
        3
    );
}

#[test]
fn examples_include_required_options_and_follow_the_subcommand() {
    assert_eq!(
        example_for("install", None),
        Some("hive install --scope user --hosts codex,claude --dry-run")
    );
    assert!(example_for("knowledge", Some("retrieve"))
        .unwrap()
        .starts_with("hive knowledge retrieve --user-root"));
    assert_eq!(
        example_for("knowledge", Some("subjects")),
        example_for("knowledge", None)
    );
    for command in COMMANDS {
        let example = command.examples.first().unwrap();
        assert!(
            example.starts_with(&format!("hive {}", command.name)),
            "{}",
            command.name
        );
        assert!(width(example) <= COLUMNS - 8, "{example}");
    }
}

#[test]
fn rejection_text_names_input_suggestion_example_and_help() {
    let rejection = Rejection {
        problem: Problem::Option,
        command: find("install"),
        input: "--dryrun",
        suggestions: vec!["--dry-run"],
        example: Some("hive install --scope user --hosts codex,claude --dry-run".to_owned()),
        help: help_command("install"),
    };
    let ko = rejection_text(&rejection, InterfaceLanguage::Ko);
    assert_eq!(
        ko,
        "처리 실패: hive install에 없는 옵션입니다: --dryrun\n혹시 이것인가요? --dry-run\n\
         예시: hive install --scope user --hosts codex,claude --dry-run\n\
         다음 단계: hive install --help 로 옵션과 예시를 확인하세요.\n"
    );
    let en = rejection_text(&rejection, InterfaceLanguage::En);
    assert!(en.contains("Did you mean? --dry-run\n"), "{en}");
    assert!(en.contains("Next: see hive install --help"), "{en}");
    let none = Rejection {
        problem: Problem::Command,
        command: None,
        input: "xyzzy",
        suggestions: Vec::new(),
        example: None,
        help: "hive --help".to_owned(),
    };
    let text = rejection_text(&none, InterfaceLanguage::Ko);
    assert!(!text.contains("혹시"), "{text}");
    assert!(text.contains("hive --help"), "{text}");
}

fn source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn rust_files(path: &Path, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).unwrap() {
            rust_files(&entry.unwrap().path(), files);
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        files.push(path.to_owned());
    }
}

/// Every `"--name"` string literal in the given source text.
fn option_literals(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (index, _) in text.match_indices("\"--") {
        let rest = &text[index + 1..];
        if let Some(end) = rest[1..].find('"') {
            let literal = &rest[..=end];
            if looks_like_option(literal) {
                found.insert(literal.to_owned());
            }
        }
    }
    found
}

/// Parser sources and the commands they serve. Ignored literals are arguments for other
/// programs (git, npm, host CLIs) or rejected test inputs, never Hive options.
#[rustfmt::skip]
const SOURCES: &[(&[&str], &[&str], &[&str])] = &[
    // The next step of a refusal that had none (OV170-425).
    (&["refusal_next.rs"], &["project"], &["--ours", "--theirs"]),
    (&["main.rs"], &["setup", "update", "usage", "advanced", "hook"], &[]),
    (&["user_setup.rs", "user_setup"], &["setup"], &[]),
    // `--marketplace` belongs to `codex plugin list` (OV170-260).
    (&["user_install.rs", "user_install"], &["install", "uninstall", "update"],
     &["--json", "--version", "--full", "--purge", "--operation", "--marketplace"]),
    // Parses nothing: its next steps name the commands that end a failed update.
    (&["update_advice.rs"], &["update", "setup", "storage"], &[]),
    // update_help names the hidden handoff protocol option the 0.17 parent passes to its child.
    (&["update.rs", "update_activation.rs", "update_activation", "update_discovery.rs", "update_bridge",
       "update_help.rs", "update_help"],
     &["update", "release"], &["--global", "--prefix", "--ignore-scripts", "--interaction", "--protocol"]),
    (&["usage_control.rs", "usage_control", "usage_install.rs", "usage_monitor.rs", "usage_monitor"],
     // `--now` and `--user` are arguments of `systemctl` (usage_monitor/os/systemd.rs).
     &["usage"], &["--cask", "--confirm-session-interruption", "--headless", "--incident", "--now",
                   "--unknown", "--user"]),
    (&["usage_tools.rs", "usage_tools", "usage_notice.rs"], &["usage"],
     &["--desktop-stop", "--mode"]),
    (&["knowledge.rs", "knowledge", "knowledge_transfer.rs", "knowledge_scan.rs", "vector.rs",
       "vector_auth.rs", "vector_batch.rs", "vector_index.rs", "vector_query.rs"],
     &["knowledge", "source-wiki", "index"],
     // The second line holds arguments of the neon, atlas and supabase CLIs (knowledge/cloud/cost.rs).
     // `--join` belongs to `hive setup`, which calls into knowledge/cloud/command.rs.
     &["--join", "--cached", "--exact", "--exclude-standard", "--local", "--nocapture", "--others", "--short", "--show-toplevel", "--version",
       "--comment", "--db-password", "--name", "--org-id", "--project-id", "--output-format", "--file", "--reveal", "--region-id", "--tier", "--type", "--username", "--yes"]),
    (&["source_wiki.rs"], &["source-wiki"], &["--other"]),
    (&["custom_agent_cli.rs"], &["agent"], &[]),
    // Removed options that are parsed only to refuse them with the fixed token name. The other two
    // are arguments of git (discord/ask.rs).
    (&["discord.rs", "discord"], &["discord"],
     &["--token-env", "--webhook-env", "--git-common-dir", "--path-format=absolute"]),
    (&["judge.rs"], &["judge"], &[]),
    (&["korean.rs"], &["korean"], &[]),
    (&["orchestration.rs"], &["orchestration"], &[]),
    (&["policy.rs", "policy"], &["policy"], &[]),
    (&["project_upgrade.rs", "project_upgrade", "project_catalog.rs", "project_catalog"], &["project"],
     &["--absolute-git-dir", "--allow-empty", "--initial-branch=main", "--max-parents=0", "--name-only",
       "--no-renames", "--porcelain", "--quiet", "--relative", "--show-toplevel", "--untracked-files=no"]),
    (&["report.rs"], &["report"], &[]),
    (&["role.rs"], &["role"], &[]),
    (&["roster.rs", "roster_models.rs", "roster_models"], &["roster"], &["--unknown"]),
    (&["design.rs"], &["design"], &[]),
    (&["migration.rs", "agent_prompt.rs"], &["migration"], &["--to"]),
    // First-run migration reads commands, never parses options of its own (OV170-089).
    (&["upgrade.rs", "upgrade"], &[], &[]),
    // auto_handoff.rs and open_work/outside.rs pass these to git and gh.
    (&["run.rs", "run"], &["run"], &["--branch", "--format=%h %s", "--git-common-dir", "--no-merges",
       "--no-optional-locks", "--path-format=absolute", "--porcelain", "--porcelain=v2", "--show-toplevel",
       "--untracked-files=normal", "--author=@me", "--contains=", "--json=number", "--json=state",
       "--limit=100", "--state=open", "--allow-empty", "--upload-pack=x"]),
    // slot_branch.rs and its test pass these to git. The review permit test asks `hive roster`.
    // identity.rs also checks the `--session` of `hive usage monitor`.
    // The approval tests call `hive usage monitor approve`.
    (&["session.rs", "session"], &["session", "roster"], &["--stop-at", "--allow-empty", "--git-dir",
       "--initial-branch=develop", "--is-ancestor", "--quiet", "--session", "--verify"]),
    // bilingual.rs parses nothing but `--user-root`; it translates the errors of these parsers.
    (&["bilingual.rs"], &["session", "usage"], &[]),
    // The overclock tests drive `hive session slot` commands too.
    (&["overclock.rs", "overclock_tests.rs"], &["overclock", "session"], &[]),
    (&["storage.rs", "disk_space.rs"], &["storage", "prune"], &[]),
    // The automatic cleanup reads --target from whichever ordinary command runs.
    // Its lane worktree step passes these to git.
    // Its agent worktree step passes these to git and gh.
    (&["cleanup.rs", "cleanup"], &[], &["--ff-only", "--format=%(upstream:track)", "--format=%ct",
        "--is-ancestor", "--porcelain", "--quiet", "--untracked-files=all", "--verify",
        "--absolute-git-dir", "--head", "--json", "--limit", "--state"]),
    // shell_targets.rs reads shell commands (git, curl, wget, cp) for the rule 1 hook.
    (&["workspace.rs", "workspace"], &["workspace"], &["--git-path", "--show-prefix", "--branch",
       "--depth", "--origin", "--output", "--output-document", "--target-directory"]),
    // `--host-update-ask` and `--scope` belong to `hive setup`, which calls into this file.
    (&["host_update.rs", "host_update_tests.rs"], &["host", "setup"], &[]),
    // Parses nothing: it reads Codex's answer about Hive's hooks.
    (&["codex_hook_trust.rs", "codex_hook_trust_tests.rs"], &[], &[]),
    (&["summon.rs"], &["summon"], &[]),
    // Parses nothing: all output of the program goes through it.
    (&["console.rs"], &[], &[]),
    (&["msg.rs", "msg"], &["msg", "stop"], &[]),
    // The usage provider adapters call codexbar and host CLIs, not Hive parsers.
    (&["usage.rs", "usage"], &[], &["--all-accounts", "--format", "--json-only", "--provider",
       "--source", "--stdio", "--version"]),
    (&["cli_help.rs", "cli_help", "display_options.rs", "sub_functions.rs", "human_output.rs",
       "human_output", "user_directives.rs", "browser.rs", "notice.rs", "user_root_argument.rs",
       "background.rs", "local_time.rs"],
     &[], &["--output"]),
    // Reads `--user-root` of whichever command failed to write there.
    (&["unwritable.rs"], &["knowledge"], &[]),
    // The last three belong to the Rust test program that its unit test starts again.
    (&["real_home_guard.rs"], &["setup", "update", "install"],
     &["--exact", "--ignored", "--test-threads"]),
];

#[test]
fn registry_lists_every_option_the_parsers_accept() {
    let root = source_root();
    let mut covered = BTreeSet::new();
    for (paths, commands, ignored) in SOURCES {
        let mut files = Vec::new();
        for path in *paths {
            rust_files(&root.join(path), &mut files);
        }
        assert!(!files.is_empty(), "{paths:?}");
        let mut allowed: BTreeSet<&str> = GLOBAL_OPTIONS.iter().copied().collect();
        for name in *commands {
            allowed.extend(find(name).unwrap_or_else(|| panic!("{name}")).options);
        }
        for file in files {
            // The registry and its tests quote ignored literals on purpose.
            if file.starts_with(root.join("cli_help")) || file == root.join("cli_help.rs") {
                covered.insert(file);
                continue;
            }
            let literals = option_literals(&std::fs::read_to_string(&file).unwrap());
            for literal in literals.iter().filter(|l| !ignored.contains(&l.as_str())) {
                assert!(
                    known_anywhere(literal),
                    "{} accepts {literal}, missing from the registry",
                    file.display()
                );
                assert!(
                    commands.is_empty() || allowed.contains(literal.as_str()),
                    "{} parses {literal}; add it to {commands:?}",
                    file.display()
                );
            }
            covered.insert(file);
        }
    }
    let mut all = Vec::new();
    rust_files(&root, &mut all);
    for file in all {
        assert!(
            covered.contains(&file),
            "{} is not mapped in SOURCES",
            file.display()
        );
    }
}

fn dispatch_source() -> String {
    let main = std::fs::read_to_string(source_root().join("main.rs")).unwrap();
    let start = main.find("fn dispatch(arguments").unwrap();
    let end = start + main[start..].find("\nstruct UsageArguments").unwrap();
    let human = main.find("fn run_human(").unwrap();
    let human_end = human + main[human..].find("\nfn version_output()").unwrap();
    format!("{}{}", &main[start..end], &main[human..human_end])
}

#[test]
fn registry_lists_every_dispatched_command() {
    let source = dispatch_source();
    let mut words = BTreeSet::new();
    for (index, _) in source.match_indices("Some(\"") {
        let rest = &source[index + 6..];
        let word = &rest[..rest.find('"').unwrap()];
        words.insert(word.to_owned());
    }
    for (index, _) in source.match_indices(" | \"") {
        let rest = &source[index + 4..];
        let word = &rest[..rest.find('"').unwrap()];
        words.insert(word.to_owned());
    }
    // Arms that are not commands: setup's own subcommand, helper workers and flags.
    for word in words
        .iter()
        .filter(|word| !word.starts_with('-') && !word.starts_with("__"))
        .filter(|word| *word != "feature")
    {
        assert!(
            find(word).is_some(),
            "dispatched command {word} is not registered"
        );
    }
    for command in COMMANDS {
        assert!(
            words.contains(command.name),
            "registered command {} is not dispatched",
            command.name
        );
    }
}

#[test]
fn registry_subcommands_exist_in_the_sources() {
    let root = source_root();
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let text: String = files
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect();
    for command in COMMANDS {
        for sub in command.subcommands {
            assert!(
                text.contains(&format!("\"{sub}\"")),
                "{} {sub} is not parsed anywhere",
                command.name
            );
        }
    }
}

fn all_help(language: InterfaceLanguage) -> Vec<(String, String)> {
    let mut helps = vec![("--help".to_owned(), top_help(language))];
    for arguments in [
        vec!["install", "--help"],
        vec!["setup", "--help"],
        vec!["setup", "--join", "--help"],
        vec!["update", "--help"],
        vec!["knowledge", "--help"],
        vec!["knowledge", "retrieve", "--help"],
        vec!["usage", "--help"],
        vec!["project", "upgrade", "--help"],
        vec!["project", "sync", "--help"],
        vec!["project", "register", "--help"],
        vec!["project", "list", "--help"],
        vec!["storage", "--help"],
    ] {
        let arguments: Vec<String> = arguments.into_iter().map(str::to_owned).collect();
        let text = help_request(&arguments, language)
            .unwrap_or_else(|| panic!("{arguments:?} has no help"));
        helps.push((arguments.join(" "), text));
    }
    helps
}

#[test]
fn help_fits_eighty_columns_and_matches_the_snapshot() {
    let mut snapshot = String::new();
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        for (arguments, text) in all_help(language) {
            for line in text.lines() {
                assert!(width(line) <= COLUMNS, "{arguments}: {line}");
                assert_eq!(line, line.trim_end(), "{arguments}: trailing space");
            }
            let code = if language == InterfaceLanguage::Ko {
                "ko"
            } else {
                "en"
            };
            write!(snapshot, "=== hive {arguments} ({code})\n{text}\n").unwrap();
        }
    }
    // One final newline, not a blank line, at the end of the file.
    snapshot.pop();
    // The snapshot records the default build; optional features such as `notion-preview` add
    // their own syntax lines, which still pass the width checks above.
    if cfg!(not(feature = "notion-preview")) {
        if std::env::var_os("HIVE_WRITE_HELP_SNAPSHOT").is_some() {
            std::fs::write(source_root().join("cli_help/help.snap"), &snapshot).unwrap();
        }
        assert_eq!(snapshot, include_str!("help.snap"));
    }
}

#[test]
fn top_help_groups_every_command_once() {
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = top_help(language);
        let mut last = 0;
        for (_, ko, en) in GROUPS {
            let title = if language == InterfaceLanguage::Ko {
                ko
            } else {
                en
            };
            let at = text
                .lines()
                .position(|line| line == title)
                .unwrap_or_else(|| panic!("{title}"));
            assert!(at > last, "{title} out of order");
            last = at;
        }
        for command in COMMANDS {
            let prefix = format!("  {} ", command.name);
            assert_eq!(
                text.lines()
                    .filter(|line| line.starts_with(&prefix))
                    .count(),
                1,
                "{}",
                command.name
            );
        }
    }
}

#[test]
fn main_command_help_has_tables_and_two_examples() {
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let ko = language == InterfaceLanguage::Ko;
        for (arguments, text) in all_help(language).into_iter().filter(|(arguments, _)| {
            arguments != "--help" && arguments != "knowledge retrieve --help"
        }) {
            for heading in if ko {
                ["필수 옵션", "선택 옵션", "예시", "전체 형식"]
            } else {
                ["Required options", "Optional", "Examples", "Full syntax"]
            } {
                assert!(
                    text.lines().any(|line| line == heading),
                    "{arguments}: {heading}"
                );
            }
            let examples = text
                .split(if ko { "\n예시\n" } else { "\nExamples\n" })
                .nth(1)
                .unwrap()
                .lines()
                .take_while(|line| !line.is_empty())
                .filter(|line| line.starts_with("  hive "))
                .count();
            assert!(examples >= 2, "{arguments}: {examples} examples");
        }
    }
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_old_usage_line_stays_reachable_from_some_help() {
    let mut usage = crate::USAGE.to_owned();
    usage.push_str(crate::SETUP_USAGE);
    usage.push_str(&knowledge_usage());
    usage.push_str(crate::update::UPDATE_USAGE);
    for line in usage
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("hive "))
    {
        let words: Vec<&str> = line.split_whitespace().collect();
        let family = words[1];
        if family == "<sub-function>" || line.ends_with("--help") {
            continue;
        }
        let arguments = vec![family.to_owned(), "--help".to_owned()];
        match help_request(&arguments, InterfaceLanguage::En) {
            Some(text) => {
                let sub = (family == "knowledge")
                    .then(|| {
                        help_request(
                            &["knowledge".into(), words[2].into(), "--help".into()],
                            InterfaceLanguage::En,
                        )
                    })
                    .flatten()
                    .unwrap_or_default();
                assert!(
                    normalized(&text).contains(&normalized(line))
                        || normalized(&sub).contains(&normalized(line)),
                    "{line}"
                );
            }
            // Other families keep their existing help path, which prints these lines.
            None => assert!(
                crate::family_help_request(&arguments).is_some()
                    || matches!(family, "source-wiki" | "hook" | "policy" | "discord"),
                "{line}"
            ),
        }
    }
}

#[test]
fn wrapping_keeps_every_word_and_indents_syntax() {
    let line = format!("    hive example {}", "--option <value> ".repeat(10));
    let wrapped = wrap(&line);
    assert!(wrapped.lines().count() > 1);
    assert!(wrapped.lines().skip(1).all(|l| l.starts_with("        ")));
    assert_eq!(normalized(&wrapped), normalized(&line));
}

#[test]
fn option_shaped_value_after_a_known_option_reaches_the_parser() {
    let arguments = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    assert!(precheck(&arguments(&["knowledge", "query", "--text", "--verbose"])).is_none());
    assert!(precheck(&arguments(&["install", "--scope", "user", "--flags"])).is_some());
}

/// OV170-354: help is found anywhere in a knowledge command, but a sentence to save or to look
/// for may read `--help` itself.
#[test]
fn knowledge_help_is_found_after_other_words_and_free_text_is_kept() {
    let help = |line: &str| {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        help_request(&words, InterfaceLanguage::En)
    };
    let first = |line: &str| help(line).unwrap().lines().next().unwrap().to_owned();
    assert_eq!(
        first("knowledge subjects list --help"),
        "hive knowledge subjects list"
    );
    assert_eq!(
        first("knowledge remember --scope global -h"),
        "hive knowledge remember"
    );
    assert_eq!(first("knowledge cloud --help"), "hive knowledge cloud");
    for line in [
        "knowledge query --text --help",
        "knowledge remember --user-statement --help",
        "setup --join neon",
    ] {
        assert_eq!(help(line), None, "{line}");
    }
}

#[test]
fn retired_top_level_commands_point_to_hive_advanced() {
    assert_eq!(MOVED_TO_ADVANCED, ["route", "prompt"]);
    for name in MOVED_TO_ADVANCED {
        assert!(find(name).is_none(), "{name} stays off the top level");
        assert!(find("advanced").unwrap().subcommands.contains(name));
        assert!(!top_level_candidates().contains(name));
    }
    assert_eq!(
        moved_example("route"),
        "hive advanced route --request <request.json>"
    );
    assert_eq!(
        moved_text("prompt", moved_example("prompt"), InterfaceLanguage::Ko),
        "처리 실패: hive prompt 명령은 hive advanced prompt로 옮겨졌습니다.\n\
         예시: hive advanced prompt validate --request <input.json> --result <result.json>\n\
         다음 단계: hive advanced --help 로 옵션과 예시를 확인하세요.\n"
    );
    assert_eq!(
        moved_text("route", moved_example("route"), InterfaceLanguage::En),
        "Failed. hive route moved to hive advanced route.\n\
         Example: hive advanced route --request <request.json>\n\
         Next: see hive advanced --help for options and examples.\n"
    );
    assert!(moved_command(&["usage".to_owned()]).is_none());
}

/// OV170-432: `hive loop` and everything below it only name what to use now.
#[test]
fn the_removed_loop_command_names_its_replacement_for_every_input() {
    assert!(find("loop").is_none());
    assert!(!top_level_candidates().contains(&"loop"));
    for rest in [
        "",
        "--help",
        "--unknown",
        "nonsense",
        "start",
        "status --loop old --target .",
        "record",
        "stop",
        "ask",
        "answer",
        "wait",
        "resume",
        "initialize",
        "validate",
        "checkpoint",
        "steer",
        "prepare",
        "recover",
    ] {
        let arguments: Vec<String> = std::iter::once("loop")
            .chain(rest.split_whitespace())
            .map(str::to_owned)
            .collect();
        assert_eq!(
            removed_command(&arguments),
            Some(ExitCode::from(2)),
            "{rest}"
        );
    }
    assert!(removed_command(&["run".to_owned(), "loop".to_owned()]).is_none());
    assert!(removed_command(&[]).is_none());
    for (language, words) in [
        (InterfaceLanguage::Ko, "남은 기록은 그대로 보존"),
        (InterfaceLanguage::En, "Existing records stay as they are"),
    ] {
        let text = removed_loop_text(language);
        assert_eq!(text.lines().count(), 1);
        for part in [
            "`hive loop`",
            "0.17.0",
            "`/goal`",
            "`autonomous-workflow`",
            words,
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
}

/// Every action a command's own help names (`hive <command> <action>`) passes the precheck, so
/// a documented action is never refused as a typo of a similar one (`register` vs `registry`).
#[test]
fn every_action_a_command_help_names_passes_the_precheck() {
    for command in COMMANDS
        .iter()
        .filter(|command| !command.subcommands.is_empty())
    {
        let request = vec![command.name.to_owned(), "--help".to_owned()];
        let Some(text) = help_request(&request, InterfaceLanguage::En) else {
            continue;
        };
        let prefix = format!("hive {} ", command.name);
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix(&prefix) else {
                continue;
            };
            let Some(action) = rest
                .split_whitespace()
                .next()
                .map(|word| word.trim_end_matches([':', ',', '.']))
            else {
                continue;
            };
            if action.starts_with(['-', '<', '[', '(']) {
                continue;
            }
            let arguments = vec![command.name.to_owned(), action.to_owned()];
            assert!(
                precheck(&arguments).is_none(),
                "`hive {} {action}` is named in its help but refused",
                command.name
            );
        }
    }
}

/// OV170-390: `hive project <action> --help` describes that action, and the help of one command
/// names every option its parser accepts.
#[test]
fn project_actions_and_index_rebuild_describe_themselves() {
    let help = |line: &str, language| {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        help_request(&words, language).unwrap()
    };
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let sync = help("project sync --help", language);
        assert!(sync.starts_with("hive project sync: "), "{sync}");
        for option in ["--target", "--check", "--apply", "--hook", "--stdin-json"] {
            assert!(sync.contains(option), "{option}: {sync}");
        }
        for other in ["--scan", "--skill-merges", "hive project upgrade"] {
            assert!(!sync.contains(other), "{other}: {sync}");
        }
    }
    let en = InterfaceLanguage::En;
    assert!(help("project repair --help", en).contains("--finish <decisions.json>"));
    assert!(help("project registry --help", en).contains("registry rebuild --scan"));
    assert!(help("project upgrade --help", en).starts_with("hive project upgrade: "));

    let index = crate::family_usage_lines("index").join("\n");
    for option in find("index").unwrap().options {
        assert!(index.contains(option), "{option}: {index}");
    }
}

fn help_of(line: &str, language: InterfaceLanguage) -> String {
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    help_request(&words, language).unwrap_or_else(|| panic!("{line} has no help"))
}

/// OV170-425: `register` and `list` showed the screen of `project upgrade`.
#[test]
fn project_register_and_list_show_their_own_help() {
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        for action in ["register", "list"] {
            let text = help_of(&format!("project {action} --help"), language);
            let title = format!("hive project {action}: ");
            assert!(text.starts_with(&title), "{text}");
            for other in ["--scan", "--skill-merges", "hive project upgrade"] {
                assert!(!text.contains(other), "{other}: {text}");
            }
        }
        let list = help_of("project list --help", language);
        assert!(!list.contains("--alias"), "{list}");
    }
}

/// OV170-425: the help of `repair` and `registry` was English in both languages.
#[test]
fn project_repair_and_registry_help_has_a_korean_screen() {
    for (action, words) in [
        ("repair", "멈춘 프로젝트 갱신"),
        ("registry", "프로젝트 목록"),
    ] {
        let line = format!("project {action} --help");
        let ko = help_of(&line, InterfaceLanguage::Ko);
        let en = help_of(&line, InterfaceLanguage::En);
        assert!(ko.contains(words), "{ko}");
        assert!(en.is_ascii(), "{en}");
        let syntax = |text: &str| syntax_lines(text, &format!("hive project {action}"));
        let registry = syntax_lines(&en, "hive project registry rebuild");
        assert_eq!(syntax(&ko), syntax(&en));
        assert_eq!(syntax_lines(&ko, "hive project registry rebuild"), registry);
        for text in [ko, en] {
            for line in text.lines() {
                assert!(width(line) <= COLUMNS, "{line}");
            }
        }
    }
}

/// OV170-425: `hive storage --help` named neither `home` nor `worktree` nor `scratch`.
#[test]
fn storage_help_describes_every_action_and_option() {
    let entry = find("storage").unwrap();
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        let text = help_of("storage --help", language);
        for action in entry.subcommands {
            let row = format!("  {action} ");
            assert!(
                text.lines().any(|line| line.starts_with(&row)),
                "{action}: {text}"
            );
        }
        for option in entry.options {
            assert!(text.contains(option), "{option}: {text}");
        }
        assert_eq!(help_of("storage worktree --help", language), text);
    }
}
