//! Sub-function notices: who acted, on exactly which targets, and with what result (OV170-034).
//!
//! Hive builds the notice from the action result, so a session can pass it on unchanged
//! instead of summarizing from memory. The actor comes from the command family owner in
//! `harness/subfunctions.toml`; the items come from per-action extractors below.
use crate::user_setup::InterfaceLanguage;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::path::Path;

/// Items shown before the rest is folded into one "and N more" line.
pub(crate) const MAX_SHOWN: usize = 10;

/// Command families that belong to no sub-function and display as "Hive".
/// `advanced` only groups moved commands; each keeps its own owner.
#[cfg(test)]
pub(crate) const UNASSIGNED_FAMILIES: &[&str] = &["advanced"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    Skipped,
    Failed,
    Planned,
}

impl Outcome {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Planned => "planned",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "done" => Self::Done,
            "skipped" => Self::Skipped,
            "failed" => Self::Failed,
            "planned" => Self::Planned,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) target: String,
    pub(crate) outcome: Outcome,
    pub(crate) reason: Option<String>,
    pub(crate) secret: bool,
    /// Where the item belongs when a notice groups its items under sub-headings: for a
    /// remembered fact, where it was stored (`user-root`, `project` or `both`).
    pub(crate) group: Option<String>,
}

impl Item {
    pub(crate) fn new(target: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            target: target.into(),
            outcome,
            reason: None,
            secret: false,
            group: None,
        }
    }

    pub(crate) fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    fn to_value(&self) -> Value {
        let mut value = json!({
            "target": if self.secret { "[secret]" } else { self.target.as_str() },
            "outcome": self.outcome.as_str(),
        });
        if let Some(reason) = &self.reason {
            value["reason"] = json!(reason);
        }
        if self.secret {
            value["secret"] = json!(true);
        }
        if let Some(group) = &self.group {
            value["group"] = json!(group);
        }
        value
    }

    fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            target: value["target"].as_str()?.to_owned(),
            outcome: Outcome::parse(value["outcome"].as_str()?)?,
            reason: value["reason"].as_str().map(str::to_owned),
            secret: value["secret"] == true,
            group: value["group"].as_str().map(str::to_owned),
        })
    }
}

/// Words for one kind of action: the operation and the result labels.
struct Words {
    operation: (&'static str, &'static str),
    planned: (&'static str, &'static str),
    done: (&'static str, &'static str),
    skipped: (&'static str, &'static str),
    nothing: (&'static str, &'static str),
}

const KNOWLEDGE: Words = Words {
    operation: ("지식 기록", "record knowledge"),
    planned: ("지식 기록 예정", "planned knowledge records"),
    done: ("새로 기록", "recorded"),
    skipped: ("같은 내용 있음", "already present"),
    nothing: ("기록할 새 지식 없음", "no new knowledge to record"),
};
const PRUNE: Words = Words {
    operation: ("오래된 파일 삭제", "remove unused files"),
    planned: ("삭제 예정", "planned removal"),
    done: ("삭제", "removed"),
    skipped: ("건너뜀", "skipped"),
    nothing: ("삭제할 파일 없음", "nothing to remove"),
};
/// Hades automatic cleanup: what Hive removed on its own before a command.
const CLEANUP: Words = Words {
    operation: ("정리", "cleanup"),
    planned: ("삭제 예정", "planned removal"),
    done: ("삭제", "removed"),
    skipped: ("건너뜀", "skipped"),
    nothing: ("정리할 항목 없음", "nothing to clean up"),
};
const CHANGE: Words = Words {
    operation: ("파일 변경", "change files"),
    planned: ("변경 예정", "planned file changes"),
    done: ("변경", "changed"),
    skipped: ("건너뜀", "skipped"),
    nothing: ("바뀐 파일 없음", "no file changes"),
};
const SYNC: Words = Words {
    operation: ("프로젝트 Hive 맞춤", "align project Hive"),
    planned: ("프로젝트 Hive 맞춤 예정", "planned project Hive alignment"),
    done: ("변경", "changed"),
    skipped: ("건너뜀", "skipped"),
    nothing: ("맞출 파일 없음", "project Hive already aligned"),
};
/// Apollon cloud copy (OV170-274). The items say what went where.
const CLOUD: Words = Words {
    operation: ("클라우드 동기화", "sync with the cloud"),
    planned: ("동기화 예정", "planned sync"),
    done: ("완료", "done"),
    skipped: ("건너뜀", "skipped"),
    nothing: ("바뀐 지식 없음", "no knowledge changes"),
};
/// Apollon project catalog: one project registered or extended (cross-project knowledge).
const CATALOG: Words = Words {
    operation: ("프로젝트 목록 등록", "register in the project catalog"),
    planned: ("등록 예정", "planned registration"),
    done: ("등록", "registered"),
    skipped: ("이미 등록됨", "already registered"),
    nothing: ("바뀐 프로젝트 없음", "no catalog changes"),
};

const SETTING: Words = Words {
    operation: ("설정 저장", "save settings"),
    planned: ("저장 예정", "planned settings"),
    done: ("저장", "saved"),
    skipped: ("같은 값 있음", "already saved"),
    nothing: ("바뀐 설정 없음", "no setting changes"),
};

/// Write actions that carry a notice. Read-only actions stay quiet.
fn words(action: &str) -> Option<&'static Words> {
    Some(match action {
        "RememberKnowledge" => &KNOWLEDGE,
        "RegisterDiscordUser" => &SETTING,
        "ConnectCloudKnowledge"
        | "SyncCloudKnowledge"
        | "DisconnectCloudKnowledge"
        | "ManageCloudComputers"
        | "ResolveCloudConflict"
        | "KeepKnowledgeHere"
        | "SyncCloudSettings"
        | "SetCloudAutoSync" => &CLOUD,
        "PruneStorage" => &PRUNE,
        "SyncProjectHarness" => &SYNC,
        "RegisterProject" => &CATALOG,
        "AddKnowledge"
        | "DeleteKnowledge"
        | "SuppressKnowledge"
        | "PromoteKnowledge"
        | "ImportKnowledge"
        | "LintKnowledge"
        | "UpdateProjectHarness"
        | "SetupHarness"
        | "SetupHiveUser"
        | "InstallHiveUser"
        | "UpdateHiveUser"
        | "UninstallHiveUser"
        | "RestoreHiveBackup"
        | "RebuildProjectRegistry"
        | "ManageHiveBackups" => &CHANGE,
        _ => return None,
    })
}

/// The command family that owns an action run from another family's command. Saving the user
/// setup is Eileithyia's work even when `hive discord register` starts it (OV170-074).
fn owning_family<'a>(action: &str, family: &'a str) -> &'a str {
    match action {
        "RegisterDiscordUser" => "setup",
        "RegisterProject" => "knowledge",
        _ => family,
    }
}

/// Owner sub-function of a command family, from `harness/subfunctions.toml`.
pub(crate) fn actor_for(family: &str) -> Option<&'static str> {
    hive_core::sub_functions::SUB_FUNCTIONS
        .iter()
        .find(|sub_function| sub_function.commands.contains(&family))
        .map(|sub_function| sub_function.display_name)
}

/// A sub-function's role in the interface language, from `harness/subfunctions.toml` (OV170-070). The
/// Skill descriptions use the same phrase, so the notice and the Skills cannot drift apart.
pub(crate) fn role_of(actor: &str, ko: bool) -> Option<&'static str> {
    hive_core::sub_functions::SUB_FUNCTIONS
        .iter()
        .find(|sub_function| sub_function.display_name == actor)
        .map(|sub_function| {
            if ko {
                sub_function.summary_ko
            } else {
                sub_function.summary_en
            }
        })
}

/// Puts the sub-function's role on its own `> ` line right after the first line of a notice.
fn with_role(text: String, role: Option<&str>) -> String {
    let Some(role) = role else {
        return text;
    };
    match text.split_once('\n') {
        Some((first, rest)) => format!("{first}\n> {role}\n{rest}"),
        None => format!("{text}\n> {role}"),
    }
}

fn kind_label(kind: &str, ko: bool) -> &str {
    match (kind, ko) {
        ("decision", true) => "결정",
        ("preference", true) => "선호",
        ("convention", true) => "관례",
        ("workflow", true) => "작업 방식",
        ("project-profile", true) => "프로젝트 정보",
        ("dependency-evidence", true) => "의존성 근거",
        ("outcome", true) => "결과",
        ("question", true) => "질문",
        (other, _) => other,
    }
}

/// Paths under the working directory become relative; the home directory becomes `~`.
pub(crate) fn display_path(path: &str) -> String {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        if let Ok(current) = std::env::current_dir() {
            if let Ok(relative) = candidate.strip_prefix(&current) {
                return relative.to_string_lossy().replace('\\', "/");
            }
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            if let Ok(relative) = candidate.strip_prefix(Path::new(&home)) {
                return format!("~/{}", relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    path.replace('\\', "/")
}

fn planned(value: &Value) -> bool {
    let code = value["code"].as_str().unwrap_or("");
    code.contains("preview")
        || code.contains("dry-run")
        || code.ends_with("-planned")
        || value["data"]["mode"] == "dry-run"
}

const MISSING_REPLACEMENT: &str = "missing-replacement";

fn knowledge_items(data: &Value) -> Vec<Item> {
    data["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|fact| {
            let kind = fact["kind"].as_str().unwrap_or("");
            let subject = fact["subject"].as_str().unwrap_or("");
            let new_text = fact["normalized_fact"].as_str().unwrap_or("");
            // A replaced fact reads "old → new" so the change is visible (OV170-076 S2).
            let replaced = fact["replaced"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|old| old["normalized_fact"].as_str())
                .collect::<Vec<_>>();
            let text = if replaced.is_empty() {
                new_text.to_owned()
            } else {
                format!("{} → {new_text}", replaced.join(" / "))
            };
            let mut target = if subject.is_empty() {
                format!("[{kind}] {text}")
            } else {
                format!("[{kind}] {subject}: {text}")
            };
            // A fact saved into a named project says which one (cross-project PR-B).
            if let Some(project) = fact["project"].as_str() {
                write!(target, " → {project}").expect("formatting a String");
            }
            let outcome = match fact["disposition"].as_str() {
                Some("noop") => Outcome::Skipped,
                Some("blocked") => Outcome::Failed,
                _ => Outcome::Done,
            };
            Item {
                target,
                outcome,
                // The earlier answer is current again because the newer file is gone.
                reason: fact["missing_replacement"]
                    .is_string()
                    .then(|| MISSING_REPLACEMENT.to_owned()),
                secret: fact["visibility"] == "confidential",
                group: fact["scope"].as_str().map(str::to_owned),
            }
        })
        .collect()
}

fn prune_items(data: &Value, planned: bool) -> Vec<Item> {
    let report = &data["report"];
    let paths = |key: &str| report[key].as_array().cloned().unwrap_or_default();
    if planned {
        return paths("candidates")
            .iter()
            .filter_map(|candidate| candidate.as_str().or_else(|| candidate["path"].as_str()))
            .map(|path| Item::new(display_path(path), Outcome::Planned))
            .collect();
    }
    let mut items: Vec<Item> = paths("removed")
        .iter()
        .filter_map(Value::as_str)
        .map(|path| Item::new(display_path(path), Outcome::Done))
        .collect();
    for skipped in paths("skipped") {
        let (path, reason) = match &skipped {
            Value::String(path) => (path.clone(), None),
            other => (
                other["path"].as_str().unwrap_or("").to_owned(),
                other["reason"].as_str().map(str::to_owned),
            ),
        };
        let item = Item::new(display_path(&path), Outcome::Skipped);
        items.push(match reason {
            Some(reason) => item.because(reason),
            None => item,
        });
    }
    items
}

/// The one saved setting of `hive discord register`; the same ID already saved is skipped.
fn discord_user_items(data: &Value) -> Vec<Item> {
    data["user_id"]
        .as_str()
        .map(|id| {
            let outcome = if data["outcome"] == "already-registered" {
                Outcome::Skipped
            } else {
                Outcome::Done
            };
            Item::new(
                format!("usage_monitor.discord.allowed_user_ids: {id}"),
                outcome,
            )
        })
        .into_iter()
        .collect()
}

/// The one project of `hive project register`, with its aliases and how it was matched.
fn catalog_items(value: &Value) -> Vec<Item> {
    let project = &value["data"]["project"];
    let Some(name) = project["name"].as_str() else {
        return Vec::new();
    };
    let aliases = project["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let target = if aliases.is_empty() {
        name.to_owned()
    } else {
        format!("{name} ({})", aliases.join(", "))
    };
    let changed = value["changed_paths"]
        .as_array()
        .is_some_and(|paths| !paths.is_empty());
    let item = Item::new(
        target,
        if changed {
            Outcome::Done
        } else {
            Outcome::Skipped
        },
    );
    match value["data"]["outcome"].as_str() {
        Some(outcome) if changed => vec![item.because(outcome)],
        _ => vec![item],
    }
}

fn path_items(value: &Value, planned: bool) -> Vec<Item> {
    let outcome = if planned {
        Outcome::Planned
    } else {
        Outcome::Done
    };
    value["changed_paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|path| Item::new(display_path(path), outcome))
        .collect()
}

/// Changed paths a `--summary` result left out: it keeps only their count (OV170-383).
fn omitted_paths(value: &Value) -> usize {
    let data = &value["data"];
    let listed = value["changed_paths"].as_array().map_or(0, Vec::len);
    if data["summary"] != true || listed > 0 {
        return 0;
    }
    data["changed_path_count"]
        .as_u64()
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0)
}

/// Items for one result: explicit `items` win, then the per-action extractor.
pub(crate) fn items(value: &Value) -> Option<Vec<Item>> {
    if let Some(existing) = value["items"].as_array() {
        return Some(existing.iter().filter_map(Item::from_value).collect());
    }
    let action = value["action"].as_str()?;
    words(action)?;
    let planned = planned(value);
    let data = &value["data"];
    Some(match action {
        "RememberKnowledge" if data["facts"].is_array() => knowledge_items(data),
        "PruneStorage" if data["report"].is_object() => prune_items(data, planned),
        "RegisterDiscordUser" => discord_user_items(data),
        "RegisterProject" => catalog_items(value),
        _ if data["items"].is_array() => data["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Item::from_value)
            .collect(),
        _ => path_items(value, planned),
    })
}

fn failed(value: &Value) -> bool {
    let listed_block = value["action"] == "RememberKnowledge"
        && value["status"] == "blocked"
        && value["code"]
            .as_str()
            .is_some_and(|code| LISTED_BLOCKS.contains(&code));
    !listed_block && value["exit_code"].as_u64().is_some_and(|code| code != 0)
}

/// Adds `actor` and `items` to a successful write result. Returns whether it changed.
pub(crate) fn decorate(value: &mut Value, family: &str) -> bool {
    if failed(value) || value.get("actor").is_some() {
        return false;
    }
    let Some(items) = items(value) else {
        return false;
    };
    let actor = value["action"]
        .as_str()
        .and_then(|action| actor_for(owning_family(action, family)));
    let Some(object) = value.as_object_mut() else {
        return false;
    };
    object.insert(
        "actor".to_owned(),
        actor.map_or(Value::Null, |name| json!(name)),
    );
    object.insert(
        "items".to_owned(),
        Value::Array(items.iter().map(Item::to_value).collect()),
    );
    true
}

/// Serializes a result and appends `actor`/`items` after its existing fields, keeping their order.
pub(crate) fn json_line(
    result: &impl serde::Serialize,
    family: &str,
) -> serde_json::Result<String> {
    let json = serde_json::to_string(result)?;
    let automatic = crate::cleanup::take_automatic();
    let not_refreshed = crate::unwritable::take();
    let mut value: Value = serde_json::from_str(&json)?;
    let decorated = decorate(&mut value, family);
    if !decorated && automatic.is_none() && not_refreshed.is_none() {
        return Ok(json);
    }
    let mut extra = if decorated {
        decorated_fields(&value)
    } else {
        json!({})
    };
    if let Some(not_refreshed) = not_refreshed {
        extra["not_refreshed"] = not_refreshed;
    }
    if let Some(outcome) = automatic {
        // What Hades removed on its own before this command, as its own notice (self-cleanup).
        let ko = crate::human_output::language() == InterfaceLanguage::Ko;
        if let Some(text) = crate::cleanup::notice_text(&outcome, ko) {
            let joined = |extra: &Value, key: &str, addition: String| match extra[key].as_str() {
                Some(existing) => format!("{existing}\n\n{addition}"),
                None => addition,
            };
            extra["notice_markdown"] = json!(joined(&extra, "notice_markdown", markdown(&text)));
            extra["notice"] = json!(joined(&extra, "notice", text));
        }
        extra["hades_cleanup"] = outcome;
    }
    let extra = serde_json::to_string(&extra)?;
    let mut spliced = json;
    spliced.pop();
    spliced.push(',');
    spliced.push_str(&extra[1..]);
    Ok(spliced)
}

/// `actor`, `items` and the notice of a decorated result.
fn decorated_fields(value: &Value) -> Value {
    let mut extra = json!({"actor": value["actor"]});
    // Generic file actions list exactly `changed_paths`; repeating them would double large
    // update results past their output budget, so the JSON keeps only actor and notice.
    let repeats_paths = value["action"]
        .as_str()
        .and_then(words)
        .is_some_and(|words| words.operation == CHANGE.operation);
    if !repeats_paths {
        extra["items"] = value["items"].clone();
    }
    if let Some(text) = render(value, crate::human_output::language()) {
        // The exact text a session copies into its final response (OV170-035). For file
        // actions the path list stays in `changed_paths`; the notice keeps its first and
        // last lines (and the sub-function's role line) so large update results stay inside their
        // output budget.
        let text = if repeats_paths {
            let lines: Vec<&str> = text.lines().collect();
            let keep = if lines.get(1).is_some_and(|line| line.starts_with("> ")) {
                2
            } else {
                1
            };
            if lines.len() > keep {
                let mut kept = lines[..keep].to_vec();
                kept.push(lines[lines.len() - 1]);
                kept.join("\n")
            } else {
                text
            }
        } else {
            text
        };
        extra["notice_alert_markdown"] = json!(alert_markdown(&text));
        extra["notice_markdown"] = json!(markdown(&text));
        extra["notice"] = json!(text);
    }
    extra
}

/// The notice as a Markdown block a session pastes unchanged, never inside a code fence
/// (OV170-069). Separators set it apart from the rest of the reply. A sub-function call is a level-one
/// heading on its own line, its role a `> ` quote line under it (OV170-070), and the
/// summary a level-two heading (maintainer choice); Hive's own notices keep one line with the
/// call in bold. Item lines stay a list and the
/// result line is its own paragraph. Words, counts and order are exactly those of the plain
/// notice; only Markdown punctuation is escaped. The Claude mod in
/// `harness/plugins/aigent-hive/hooks/notices.tsx` recognizes this exact shape.
pub(crate) fn markdown(text: &str) -> String {
    format!("---\n\n{}\n\n---", markdown_blocks(text).join("\n\n"))
}

/// The notice as a GitHub-style Markdown alert block (`> [!NOTE|TIP|IMPORTANT|WARNING|CAUTION]`)
/// for hosts that render alerts natively such as Antigravity. Words, counts, role quote and order
/// match `markdown()`, with the alert container replacing the outer `---` separators.
pub(crate) fn alert_markdown(text: &str) -> String {
    let kind = alert_kind(text);
    let body = markdown_blocks(text).join("\n\n");
    let mut out = format!("> [!{kind}]");
    for line in body.lines() {
        out.push('\n');
        if line.is_empty() {
            out.push('>');
        } else {
            out.push_str("> ");
            out.push_str(line);
        }
    }
    out
}

fn alert_kind(text: &str) -> &'static str {
    let first = text.lines().next().unwrap_or_default();
    let actor = first.split_whitespace().next().unwrap_or_default();
    match actor {
        "Hades" => "CAUTION",
        "Eileithyia" => "WARNING",
        "Athena" | "Hephaistos" | "Aphrodite" => "IMPORTANT",
        "Artemis" | "Demeter" => "TIP",
        "Apollon" | "Poseidon" | "Aither" => "NOTE",
        _ => {
            let body = text.split_once('\n').map_or("", |(_, rest)| rest);
            if body.contains("(실패:")
                || body.contains("(실패)")
                || body.contains("(failed:")
                || body.contains("(failed)")
            {
                "CAUTION"
            } else if body.contains("(건너뜀: ") || body.contains("(skipped: ") {
                "WARNING"
            } else {
                "NOTE"
            }
        }
    }
}

fn markdown_blocks(text: &str) -> Vec<String> {
    let mut lines = text.lines().peekable();
    let first = lines.next().unwrap_or_default();
    let (called, rest) = match first.split_once(" · ") {
        Some((called, rest)) => (called, Some(rest)),
        None => (first, None),
    };
    let sub_function = !called.starts_with("Hive ");
    let mut blocks = Vec::new();
    if sub_function {
        blocks.push(format!("# {}", heading(called)));
        if let Some(role) = lines.next_if(|line| line.starts_with("> ")) {
            blocks.push(format!("> {}", escape(&role[2..])));
        }
    }
    blocks.extend(match (sub_function, rest) {
        (true, Some(rest)) => vec![format!("## {}", heading(rest))],
        (true, None) => vec![],
        (false, Some(rest)) => vec![format!("**{}** · {}", escape(called), escape(rest))],
        (false, None) => vec![format!("**{}**", escape(called))],
    });
    let mut list: Vec<String> = Vec::new();
    for line in lines {
        if let Some(item) = line.strip_prefix("- ") {
            list.push(format!("- {}", escape_start(&escape(item))));
            continue;
        }
        if !list.is_empty() {
            blocks.push(list.join("\n"));
            list.clear();
        }
        if sub_function && is_group_heading(line) {
            blocks.push(format!("### {}", heading(line)));
            continue;
        }
        if !line.trim().is_empty() {
            blocks.push(escape_start(&escape(line)));
        }
    }
    if !list.is_empty() {
        blocks.push(list.join("\n"));
    }
    blocks
}

/// Heading text: inline escapes, and a trailing `#` kept from reading as a closing sequence.
fn heading(text: &str) -> String {
    let escaped = escape(text);
    match escaped.strip_suffix('#') {
        Some(head) => format!("{head}\\#"),
        None => escaped,
    }
}

/// Escapes inline Markdown punctuation outside code spans. Unbalanced backticks are
/// escaped too, so a stray one cannot swallow the rest of the reply.
fn escape(text: &str) -> String {
    let balanced = text.matches('`').count().is_multiple_of(2);
    let mut out = String::with_capacity(text.len());
    let mut in_code = false;
    for character in text.chars() {
        if character == '`' && balanced {
            in_code = !in_code;
            out.push(character);
            continue;
        }
        if !in_code && matches!(character, '\\' | '`' | '*' | '_' | '<' | '~') {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// Keeps a line from opening a heading, quote, list or rule of its own.
fn escape_start(text: &str) -> String {
    if text.starts_with(['#', '>', '-', '+', '=']) {
        return format!("\\{text}");
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && text[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &text[..digits], &text[digits..]);
    }
    text.to_owned()
}

fn count(items: &[Item], outcome: Outcome) -> usize {
    items.iter().filter(|item| item.outcome == outcome).count()
}

/// A path that ends with a slash is a whole folder a result names once, such as a bundled source
/// an update copies; it is counted apart from the files (OV170-405).
fn split_folders(items: Vec<Item>) -> (Vec<Item>, Vec<Item>) {
    items
        .into_iter()
        .partition(|item| !item.target.ends_with('/'))
}

/// Whether the result's notice is the one-line "nothing to do" form: no item was done, planned
/// or failed. That line names no cause, so the result's own message must stay beside it.
pub(crate) fn reports_nothing(value: &Value) -> bool {
    omitted_paths(value) == 0
        && value["items"].as_array().is_some_and(|items| {
            items
                .iter()
                .filter_map(Item::from_value)
                .all(|item| item.outcome == Outcome::Skipped)
        })
}

/// The folder count of the first line, then the items: files first, folded after `MAX_SHOWN`.
fn push_folded(out: &mut String, mut items: Vec<Item>, folders: Vec<Item>, action: &str, ko: bool) {
    if !folders.is_empty() {
        let count = folders.len();
        if ko {
            write!(out, ", 폴더 {count}개")
        } else {
            write!(out, ", folders: {count}")
        }
        .expect("formatting a String");
    }
    items.extend(folders);
    push_items(out, &items, action, ko, MAX_SHOWN);
    if items.len() > MAX_SHOWN {
        let rest = items.len() - MAX_SHOWN;
        if ko {
            write!(out, "\n- 외 {rest}개(전체 목록: 같은 명령에 --output json)")
        } else {
            write!(
                out,
                "\n- and {rest} more (full list: rerun with --output json)"
            )
        }
        .expect("formatting a String");
    }
}

/// Human notice block, or `None` when the result carries no notice.
pub(crate) fn render(value: &Value, language: InterfaceLanguage) -> Option<String> {
    let ko = language == InterfaceLanguage::Ko;
    let pick = |pair: (&'static str, &'static str)| if ko { pair.0 } else { pair.1 };
    let action = value["action"].as_str()?;
    let words = words(action)?;
    let items: Vec<Item> = value["items"]
        .as_array()?
        .iter()
        .filter_map(Item::from_value)
        .collect();
    let actor = value["actor"].as_str().unwrap_or("Hive");
    let role = role_of(actor, ko);
    let called = if ko {
        format!("{actor} 호출")
    } else {
        format!("{actor} called")
    };
    // Omitted paths are counted but cannot be listed.
    let omitted = omitted_paths(value);
    let (items, folders) = if words.operation == CHANGE.operation {
        split_folders(items)
    } else {
        (items, Vec::new())
    };
    let (done, skipped, failures, planned) = (
        count(&items, Outcome::Done) + omitted,
        count(&items, Outcome::Skipped),
        count(&items, Outcome::Failed),
        count(&items, Outcome::Planned),
    );
    let previewing = done == 0 && (planned > 0 || count(&folders, Outcome::Planned) > 0);
    let versions = (
        value["data"]["from_version"].as_str(),
        value["data"]["to_version"].as_str(),
    );
    if done == 0 && failures == 0 && planned == 0 && folders.is_empty() {
        let mut line = format!("{called} · {}", pick(words.nothing));
        if skipped > 0 {
            if ko {
                write!(
                    line,
                    "({} {skipped}개 이미 있음)",
                    pick(words.skipped).trim_end_matches(" 있음")
                )
            } else {
                write!(line, " ({skipped} {})", pick(words.skipped))
            }
            .expect("formatting a String");
        }
        return Some(with_role(line, role));
    }
    let operation = match versions {
        (Some(from), Some(to)) if action == "SyncProjectHarness" => {
            if ko {
                format!("프로젝트 Hive {from} → {to}, 파일")
            } else {
                format!("project Hive {from} → {to}, files")
            }
        }
        _ if previewing => pick(words.planned).to_owned(),
        _ => pick(words.operation).to_owned(),
    };
    let total = items.len() + omitted;
    let mut out = if ko {
        format!("{called} · {operation} {total}개")
    } else {
        format!("{called} · {operation}: {total}")
    };
    let folder_count = folders.len();
    push_folded(&mut out, items, folders, action, ko);
    let mut parts = Vec::new();
    if planned > 0 || previewing {
        parts.push(format!("{} {planned}", pick(words.planned)));
    }
    if done > 0 || !(previewing || planned > 0) {
        parts.push(format!("{} {done}", pick(words.done)));
    }
    if folder_count > 0 {
        parts.push(format!("{} {folder_count}", pick(("폴더", "folders"))));
    }
    parts.push(format!("{} {skipped}", pick(words.skipped)));
    if failures > 0 {
        let label = if action == "RememberKnowledge" {
            ("기록 안 함", "not recorded")
        } else {
            ("실패", "failed")
        };
        parts.push(format!("{} {failures}", pick(label)));
    }
    write!(out, "\n{} {}", pick(("결과:", "Result:")), parts.join(", "))
        .expect("formatting a String");
    Some(with_role(out, role))
}

/// The Hades notice for an automatic cleanup. Unlike action notices it never folds items: every
/// removed and skipped path is named.
pub(crate) fn cleanup_notice(items: &[Item], ko: bool) -> String {
    let pick = |pair: (&'static str, &'static str)| if ko { pair.0 } else { pair.1 };
    let actor = hive_core::sub_functions::SUB_FUNCTIONS
        .iter()
        .find(|sub_function| sub_function.name == "hades")
        .map_or("Hades", |sub_function| sub_function.display_name);
    let total = items.len();
    let mut out = if ko {
        format!("{actor} 호출 · {} {total}개", pick(CLEANUP.operation))
    } else {
        format!("{actor} called · {}: {total}", pick(CLEANUP.operation))
    };
    push_items(&mut out, items, "", ko, usize::MAX);
    write!(
        out,
        "\n{} {} {}, {} {}",
        pick(("결과:", "Result:")),
        pick(CLEANUP.done),
        count(items, Outcome::Done),
        pick(CLEANUP.skipped),
        count(items, Outcome::Skipped)
    )
    .expect("formatting a String");
    with_role(out, role_of(actor, ko))
}

/// Where a remembered fact was stored, in the order its sub-headings appear (maintainer
/// choice, 2026-12-08): global Hive knowledge, this project only, both.
/// A fact saved into a project named with `--project` follows, its project named on its line.
/// Facts that were not recorded come last, under a heading that says why.
const KNOWLEDGE_GROUPS: [(&str, (&str, &str)); 9] = [
    (
        "user-root",
        ("전역 Hive 지식에 저장", "Saved to global Hive knowledge"),
    ),
    (
        "project",
        ("이 프로젝트에만 저장", "Saved only for this project"),
    ),
    ("both", ("둘 다", "Saved to both")),
    (
        "other-project",
        ("다른 프로젝트에 저장", "Saved to another project"),
    ),
    (
        "needs-scope",
        (
            "저장 범위 선택 필요 (기록 안 함)",
            "Needs a scope choice (not recorded)",
        ),
    ),
    (
        "project-not-found",
        (
            "프로젝트를 찾지 못함 (기록 안 함)",
            "Project not found (not recorded)",
        ),
    ),
    (
        "directive",
        (
            "지침에 넣어야 함 (기록 안 함)",
            "Needs a directive (not recorded)",
        ),
    ),
    (
        "no-project-store",
        (
            "프로젝트 저장소 없음 (기록 안 함)",
            "No project store (not recorded)",
        ),
    ),
    (
        "names-project",
        (
            "프로젝트 이름이 든 전역 사실 (기록 안 함)",
            "Global fact names a project (not recorded)",
        ),
    ),
];

/// Blocked remember results that still list their facts: the facts had no project store, no
/// scope or no single named project, so the notice lists each one under why it waits (other
/// blocked results stay quiet).
const LISTED_BLOCKS: [&str; 7] = [
    "hive.knowledge-needs-directive",
    "hive.knowledge-project-fact-in-global",
    "hive.knowledge-no-project-store",
    "hive.knowledge-scope-required",
    "hive.knowledge-project-unknown",
    "hive.knowledge-project-ambiguous",
    "hive.knowledge-project-catalog-unavailable",
];

/// Whether a plain notice line is a knowledge group sub-heading.
fn is_group_heading(line: &str) -> bool {
    KNOWLEDGE_GROUPS
        .iter()
        .any(|(_, (ko, en))| line == *ko || line == *en)
}

/// One line per shown item; skipped and failed items carry their reason. Remembered facts
/// that say where they were stored are grouped under one sub-heading line per place, shown
/// even when every fact went to the same place.
fn push_items(out: &mut String, items: &[Item], action: &str, ko: bool, limit: usize) {
    let pick = |pair: (&'static str, &'static str)| if ko { pair.0 } else { pair.1 };
    let rank = |item: &Item| {
        KNOWLEDGE_GROUPS
            .iter()
            .position(|(group, _)| item.group.as_deref() == Some(*group))
            .unwrap_or(KNOWLEDGE_GROUPS.len())
    };
    let mut shown: Vec<&Item> = items.iter().collect();
    if action == "RememberKnowledge" {
        shown.sort_by_key(|item| rank(item));
    }
    let mut current = None;
    for item in shown.into_iter().take(limit) {
        if action == "RememberKnowledge" {
            let place = KNOWLEDGE_GROUPS.get(rank(item));
            if let Some((group, label)) = place.filter(|(group, _)| current != Some(*group)) {
                current = Some(*group);
                out.push('\n');
                out.push_str(pick(*label));
            }
        }
        let target = if item.secret {
            pick(("비밀 정보라 표시 안 함", "hidden: secret")).to_owned()
        } else if action == "RememberKnowledge" {
            relabel_kind(&item.target, ko)
        } else {
            item.target.clone()
        };
        out.push_str("\n- ");
        out.push_str(&target);
        if item.reason.as_deref() == Some(MISSING_REPLACEMENT) {
            out.push_str(pick((
                " (바꾼 새 지식의 파일이 없어져 이 지식을 다시 현재 답으로 되살림)",
                " (the file of the newer fact is missing, so this fact is current again)",
            )));
        }
        let mark = match item.outcome {
            Outcome::Skipped => Some(pick(("건너뜀", "skipped"))),
            Outcome::Failed => Some(pick(("실패", "failed"))),
            Outcome::Done | Outcome::Planned => None,
        };
        if let Some(mark) = mark.filter(|_| action != "RememberKnowledge") {
            write!(out, " ({mark}").expect("formatting a String");
            if let Some(reason) = &item.reason {
                write!(out, ": {reason}").expect("formatting a String");
            }
            out.push(')');
        }
    }
}

fn relabel_kind(target: &str, ko: bool) -> String {
    let Some(rest) = target.strip_prefix('[') else {
        return target.to_owned();
    };
    let Some((kind, tail)) = rest.split_once(']') else {
        return target.to_owned();
    };
    format!("[{}]{tail}", kind_label(kind, ko))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::needless_pass_by_value)]
    fn result(action: &str, data: Value, paths: &[&str]) -> Value {
        json!({"schema_version": 1, "action": action, "status": "success", "exit_code": 0,
               "code": "hive.test", "message": "m", "changed_paths": paths, "evidence": [],
               "next_action": null, "data": data})
    }

    fn fact(kind: &str, subject: &str, text: &str, disposition: &str) -> Value {
        json!({"kind": kind, "subject": subject, "normalized_fact": text,
               "disposition": disposition, "visibility": "shared"})
    }

    #[test]
    fn knowledge_notice_names_sub_function_and_every_fact() {
        let mut value = result(
            "RememberKnowledge",
            json!({"facts": [
                scoped(fact("decision", "hive/setup", "Hive가 없는 프로젝트에는 .hive/를 만들지 않음", "insert"), "user-root"),
                scoped(fact("preference", "hive/update", "전역 Hive만 업데이트하면 프로젝트가 따라옴", "insert"), "user-root"),
                scoped(fact("decision", "hive/update", ".hive/project.toml·.hive/project.lock 형식", "insert"), "user-root"),
            ]}),
            &[],
        );
        assert!(decorate(&mut value, "knowledge"));
        assert_eq!(value["actor"], "Apollon");
        // One place only: its sub-heading still shows (maintainer choice, 2026-12-08).
        assert_eq!(
            render(&value, InterfaceLanguage::Ko).unwrap(),
            "Apollon 호출 · 지식 기록 3개\n\
             > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
             전역 Hive 지식에 저장\n\
             - [결정] hive/setup: Hive가 없는 프로젝트에는 .hive/를 만들지 않음\n\
             - [선호] hive/update: 전역 Hive만 업데이트하면 프로젝트가 따라옴\n\
             - [결정] hive/update: .hive/project.toml·.hive/project.lock 형식\n\
             결과: 새로 기록 3, 같은 내용 있음 0"
        );
    }

    fn scoped(mut fact: Value, scope: &str) -> Value {
        fact["scope"] = json!(scope);
        fact
    }

    /// Apollon groups facts by where they were stored, in a fixed order, under level-three
    /// sub-headings in the Markdown notice (maintainer choice, 2026-12-08).
    #[test]
    fn knowledge_notice_groups_facts_by_where_they_were_stored() {
        let mut value = result(
            "RememberKnowledge",
            json!({"facts": [
                scoped(fact("decision", "a", "project fact", "insert"), "project"),
                scoped(fact("decision", "b", "shared fact", "insert"), "both"),
                scoped(fact("decision", "c", "global fact", "insert"), "user-root"),
                scoped(fact("decision", "d", "second project fact", "insert"), "project"),
            ]}),
            &[],
        );
        assert!(decorate(&mut value, "knowledge"));
        let ko = render(&value, InterfaceLanguage::Ko).unwrap();
        assert_eq!(
            ko,
            "Apollon 호출 · 지식 기록 4개\n\
             > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
             전역 Hive 지식에 저장\n\
             - [결정] c: global fact\n\
             이 프로젝트에만 저장\n\
             - [결정] a: project fact\n\
             - [결정] d: second project fact\n\
             둘 다\n\
             - [결정] b: shared fact\n\
             결과: 새로 기록 4, 같은 내용 있음 0"
        );
        let en = render(&value, InterfaceLanguage::En).unwrap();
        for label in [
            "Saved to global Hive knowledge",
            "Saved only for this project",
            "Saved to both",
        ] {
            assert!(en.contains(&format!("\n{label}\n")), "{en}");
        }
        let block = markdown(&ko);
        assert!(
            block.contains(
                "### 전역 Hive 지식에 저장\n\n- [결정] c: global fact\n\n### 이 프로젝트에만 저장"
            ),
            "{block}"
        );
        assert!(block.contains("\n\n### 둘 다\n\n"), "{block}");
    }

    /// A project fact with no project store is blocked, and the notice still lists each fact
    /// under a heading that says where it belongs and that nothing was recorded.
    #[test]
    fn blocked_project_facts_are_listed_under_a_not_recorded_heading() {
        for (code, group, ko_heading, en_heading) in [
            (
                "hive.knowledge-needs-directive",
                "directive",
                "지침에 넣어야 함 (기록 안 함)",
                "Needs a directive (not recorded)",
            ),
            (
                "hive.knowledge-no-project-store",
                "no-project-store",
                "프로젝트 저장소 없음 (기록 안 함)",
                "No project store (not recorded)",
            ),
            (
                "hive.knowledge-scope-required",
                "needs-scope",
                "저장 범위 선택 필요 (기록 안 함)",
                "Needs a scope choice (not recorded)",
            ),
            (
                "hive.knowledge-project-unknown",
                "project-not-found",
                "프로젝트를 찾지 못함 (기록 안 함)",
                "Project not found (not recorded)",
            ),
        ] {
            let mut value = result(
                "RememberKnowledge",
                json!({"recorded": false, "facts": [
                    scoped(fact("convention", "release/notes", "first rule", "blocked"), group),
                    scoped(fact("preference", "design/files", "second rule", "blocked"), group),
                ]}),
                &[],
            );
            value["status"] = json!("blocked");
            value["exit_code"] = json!(3);
            value["code"] = json!(code);
            assert!(decorate(&mut value, "knowledge"));
            let ko = render(&value, InterfaceLanguage::Ko).unwrap();
            assert_eq!(
                ko,
                format!(
                    "Apollon 호출 · 지식 기록 2개\n\
                     > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
                     {ko_heading}\n\
                     - [관례] release/notes: first rule\n\
                     - [선호] design/files: second rule\n\
                     결과: 새로 기록 0, 같은 내용 있음 0, 기록 안 함 2"
                )
            );
            let en = render(&value, InterfaceLanguage::En).unwrap();
            assert!(en.contains(&format!("\n{en_heading}\n")), "{en}");
            assert!(markdown(&ko).contains(&format!("### {ko_heading}\n\n- ")));
        }
        // A rule-conflict block stays quiet: it asks a question instead.
        let mut conflict = result("RememberKnowledge", json!({"facts": []}), &[]);
        conflict["status"] = json!("blocked");
        conflict["exit_code"] = json!(3);
        conflict["code"] = json!("hive.knowledge-rule-conflict");
        assert!(!decorate(&mut conflict, "knowledge"));
    }

    #[test]
    fn replaced_knowledge_shows_old_and_new_fact() {
        let mut replaced = fact(
            "preference",
            "report/theme",
            "보고서는 밝은 테마",
            "supersede",
        );
        replaced["replaced"] =
            json!([{"claim_id": "claim-old", "normalized_fact": "보고서는 어두운 테마"}]);
        let mut value = result("RememberKnowledge", json!({"facts": [replaced]}), &[]);
        decorate(&mut value, "knowledge");
        let rendered = render(&value, InterfaceLanguage::Ko).unwrap();
        assert!(
            rendered.contains("- [선호] report/theme: 보고서는 어두운 테마 → 보고서는 밝은 테마\n"),
            "{rendered}"
        );
    }

    #[test]
    fn unchanged_knowledge_is_one_line() {
        let mut value = result(
            "RememberKnowledge",
            json!({"facts": [
                fact("decision", "a", "x", "noop"), fact("decision", "a", "y", "noop"),
                fact("decision", "a", "z", "noop"),
            ]}),
            &[],
        );
        decorate(&mut value, "knowledge");
        assert_eq!(
            render(&value, InterfaceLanguage::Ko).unwrap(),
            "Apollon 호출 · 기록할 새 지식 없음(같은 내용 3개 이미 있음)\n> Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전"
        );
        assert_eq!(
            render(&value, InterfaceLanguage::En).unwrap(),
            "Apollon called · no new knowledge to record (3 already present)\n> Saves, searches and maintains Hive knowledge and moves it to another computer."
        );
    }

    #[test]
    fn prune_notice_counts_removed_and_skipped_with_reasons() {
        let mut value = result(
            "PruneStorage",
            json!({"report": {
            "candidates": [], "removed": ["docs/plan/00.md", "docs/plan/02.md"],
            "skipped": [{"path": "docs/plan/03.md", "reason": "in use"}]}}),
            &[],
        );
        decorate(&mut value, "storage");
        assert_eq!(
            render(&value, InterfaceLanguage::Ko).unwrap(),
            "Hades 호출 · 오래된 파일 삭제 3개\n> Hive가 만든 임시 파일을 알아서 정리하고 저장 공간을 측정하며 정리할 파일을 미리 보여 줌\n- docs/plan/00.md\n- docs/plan/02.md\n\
             - docs/plan/03.md (건너뜀: in use)\n결과: 삭제 2, 건너뜀 1"
        );
    }

    #[test]
    fn preview_lists_planned_removals_before_approval() {
        let mut value = result(
            "PruneStorage",
            json!({"mode": "dry-run", "report": {
            "candidates": ["a.exe"], "removed": [], "skipped": []}}),
            &[],
        );
        value["code"] = json!("hive.storage-prune-previewed");
        decorate(&mut value, "prune");
        assert_eq!(
            render(&value, InterfaceLanguage::Ko).unwrap(),
            "Hades 호출 · 삭제 예정 1개\n> Hive가 만든 임시 파일을 알아서 정리하고 저장 공간을 측정하며 정리할 파일을 미리 보여 줌\n- a.exe\n결과: 삭제 예정 1, 건너뜀 0"
        );
    }

    #[test]
    fn long_lists_fold_after_ten_and_secrets_stay_hidden() {
        let paths: Vec<String> = (0..12).map(|n| format!("f{n}.md")).collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        let mut value = result("UpdateProjectHarness", json!({}), &refs);
        decorate(&mut value, "project");
        let text = render(&value, InterfaceLanguage::En).unwrap();
        assert!(text.starts_with("Eileithyia called · change files: 12\n> Sets up Hive for the user or a project and installs Hive updates.\n- f0.md"));
        assert!(text.contains("\n- f9.md\n- and 2 more (full list: rerun with --output json)\n"));
        assert!(!text.contains("f10.md"));
        assert!(text.ends_with("Result: changed 12, skipped 0"));
        let mut secret = result(
            "RememberKnowledge",
            json!({"facts": [
            {"kind": "decision", "normalized_fact": "token is abc", "disposition": "insert",
             "visibility": "confidential"}]}),
            &[],
        );
        decorate(&mut secret, "knowledge");
        assert_eq!(secret["items"][0]["target"], "[secret]");
        let text = render(&secret, InterfaceLanguage::Ko).unwrap();
        assert!(
            text.contains("- 비밀 정보라 표시 안 함") && !text.contains("abc"),
            "{text}"
        );
    }

    #[test]
    fn failures_carry_reasons_and_unassigned_families_show_hive() {
        let mut value = result("UpdateProjectHarness", json!({}), &[]);
        value["items"] = json!([{"target": "a.md", "outcome": "done"},
                                {"target": "b.md", "outcome": "failed", "reason": "locked"}]);
        assert_eq!(
            render(&value, InterfaceLanguage::Ko).unwrap(),
            "Hive 호출 · 파일 변경 2개\n- a.md\n- b.md (실패: locked)\n결과: 변경 1, 건너뜀 0, 실패 1"
        );
    }

    /// OV170-405: an update names a bundled source once, as its folder. A folder is no file.
    #[test]
    fn folders_are_counted_apart_from_files() {
        let paths = [
            ".agents/skills/design-curate/SKILL.md",
            ".agents/skills/design-curate/references/conflicts.md",
            ".agents/skills/design-curate/references/upstream/hallmark/",
        ];
        let mut value = result("UpdateHiveUser", json!({}), &paths);
        decorate(&mut value, "update");
        for (language, first, last) in [
            (
                InterfaceLanguage::Ko,
                "Eileithyia 호출 · 파일 변경 2개, 폴더 1개",
                "결과: 변경 2, 폴더 1, 건너뜀 0",
            ),
            (
                InterfaceLanguage::En,
                "Eileithyia called · change files: 2, folders: 1",
                "Result: changed 2, folders 1, skipped 0",
            ),
        ] {
            let text = render(&value, language).unwrap();
            assert_eq!(text.lines().next(), Some(first));
            assert_eq!(text.lines().last(), Some(last));
        }
        let mut only_folder = result("UpdateHiveUser", json!({}), &paths[2..]);
        decorate(&mut only_folder, "update");
        let text = render(&only_folder, InterfaceLanguage::Ko).unwrap();
        assert!(text.contains("· 파일 변경 0개, 폴더 1개\n"), "{text}");
        assert!(text.ends_with("결과: 변경 0, 폴더 1, 건너뜀 0"), "{text}");
    }

    #[test]
    fn sync_notice_names_versions() {
        let mut value = result(
            "SyncProjectHarness",
            json!({"from_version": "0.17.1", "to_version": "0.17.2"}),
            &["a", "b", "c", "d"],
        );
        decorate(&mut value, "project");
        let text = render(&value, InterfaceLanguage::Ko).unwrap();
        assert!(
            text.starts_with("Eileithyia 호출 · 프로젝트 Hive 0.17.1 → 0.17.2, 파일 4개\n"),
            "{text}"
        );
    }

    #[test]
    fn failed_results_and_read_only_actions_get_no_notice() {
        let mut failed = result("RememberKnowledge", json!({}), &[]);
        failed["exit_code"] = json!(2);
        assert!(!decorate(&mut failed, "knowledge"));
        let mut query = result("QueryKnowledge", json!({}), &["x"]);
        assert!(!decorate(&mut query, "knowledge"));
    }

    #[test]
    fn json_line_keeps_field_order_and_appends_notice() {
        let value = result("UpdateProjectHarness", json!({}), &["a.md"]);
        let line = json_line(&value, "project").unwrap();
        assert!(
            line.contains(",\"actor\":\"Eileithyia\",\"notice\":\"Eileithyia called"),
            "{line}"
        );
        assert!(
            !line.contains("\"items\""),
            "file actions do not repeat changed_paths"
        );
        let sync = result("SyncProjectHarness", json!({}), &["a.md"]);
        let line = json_line(&sync, "project").unwrap();
        assert!(
            line.contains("\"items\":[{\"outcome\":\"done\",\"target\":\"a.md\"}]"),
            "{line}"
        );
        let plain = result("QueryKnowledge", json!({}), &[]);
        assert_eq!(
            json_line(&plain, "knowledge").unwrap(),
            serde_json::to_string(&plain).unwrap()
        );
    }

    #[test]
    fn sub_function_notices_state_the_role_from_subfunctions_toml_and_hive_notices_do_not() {
        for sub_function in hive_core::sub_functions::SUB_FUNCTIONS {
            for ko in [true, false] {
                let role = role_of(sub_function.display_name, ko).unwrap();
                let description = if ko {
                    sub_function.description_ko
                } else {
                    sub_function.description_en
                };
                assert!(
                    !role.is_empty() && description.contains(role),
                    "{}",
                    sub_function.name
                );
            }
        }
        assert_eq!(role_of("Hive", true), None);
        let mut value = result("UpdateProjectHarness", json!({}), &["a.md"]);
        value["items"] = json!([{"target": "a.md", "outcome": "done"}]);
        let text = render(&value, InterfaceLanguage::Ko).unwrap();
        assert!(!text.contains("\n> "), "{text}");
        let line = json_line(
            &result("UpdateProjectHarness", json!({}), &["a.md", "b.md"]),
            "project",
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            parsed["notice"],
            "Eileithyia called · change files: 2\n> Sets up Hive for the user or a project and installs Hive updates.\nResult: changed 2, skipped 0"
        );
        assert_eq!(
            parsed["notice_markdown"],
            "---\n\n# Eileithyia called\n\n> Sets up Hive for the user or a project and installs Hive updates.\n\n## change files: 2\n\nResult: changed 2, skipped 0\n\n---"
        );
    }

    #[test]
    fn markdown_notice_is_a_separated_block_with_the_same_words() {
        let plain = "Apollon 호출 · 지식 기록 2개\n\
                     > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
                     - [결정] hive/setup: .hive/ 금지\n\
                     - [선호] a_b: *별* <태그> `code_span*` ~/x\n\
                     결과: 새로 기록 2, 같은 내용 있음 0";
        assert_eq!(
            markdown(plain),
            "---\n\n# Apollon 호출\n\n> Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\n## 지식 기록 2개\n\n\
             - [결정] hive/setup: .hive/ 금지\n\
             - [선호] a\\_b: \\*별\\* \\<태그> `code_span*` \\~/x\n\n\
             결과: 새로 기록 2, 같은 내용 있음 0\n\n---"
        );
        assert_eq!(
            markdown("Apollon called · no new knowledge to record (3 already present)"),
            "---\n\n# Apollon called\n\n## no new knowledge to record (3 already present)\n\n---"
        );
    }

    #[test]
    fn hive_notices_keep_one_bold_line_and_headings_cannot_close_early() {
        assert_eq!(
            markdown("Hive 호출 · 파일 변경 1개\n- a.md\n결과: 변경 1, 건너뜀 0"),
            "---\n\n**Hive 호출** · 파일 변경 1개\n\n- a.md\n\n결과: 변경 1, 건너뜀 0\n\n---"
        );
        assert_eq!(
            markdown("Hades 호출 · C#"),
            "---\n\n# Hades 호출\n\n## C\\#\n\n---"
        );
    }

    #[test]
    fn markdown_items_cannot_open_blocks_or_swallow_the_reply() {
        let text = markdown("Hades 호출 · 오래된 파일 삭제 3개\n- # head\n- 1. one\n- odd ` tick\n결과: 삭제 3, 건너뜀 0");
        assert!(
            text.contains("\n- \\# head\n- 1\\. one\n- odd \\` tick\n\n결과:"),
            "{text}"
        );
    }

    #[test]
    fn json_line_carries_markdown_beside_the_plain_notice() {
        let mut value = result(
            "RememberKnowledge",
            json!({"facts": [fact("decision", "a", "x", "insert")]}),
            &[],
        );
        value.as_object_mut().unwrap().remove("items");
        let line = json_line(&value, "knowledge").unwrap();
        let parsed: Value = serde_json::from_str(&line).unwrap();
        let plain = parsed["notice"].as_str().unwrap();
        assert_eq!(parsed["notice_markdown"].as_str().unwrap(), markdown(plain));
        assert!(!parsed["notice_markdown"].as_str().unwrap().contains("```"));
        assert_eq!(
            parsed["notice_alert_markdown"].as_str().unwrap(),
            alert_markdown(plain)
        );
        assert!(parsed["notice_alert_markdown"]
            .as_str()
            .unwrap()
            .starts_with("> [!NOTE]\n> # Apollon "));
        assert!(!parsed["notice_alert_markdown"]
            .as_str()
            .unwrap()
            .contains("```"));
    }

    #[test]
    fn alert_markdown_uses_github_alerts_for_sub_functions_and_hive_tones() {
        let plain = "Apollon 호출 · 지식 기록 2개\n\
                     > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
                     - [결정] hive/setup: .hive/ 금지\n\
                     - [선호] a_b: *별* <태그> `code_span*` ~/x\n\
                     결과: 새로 기록 2, 같은 내용 있음 0";
        assert_eq!(
            alert_markdown(plain),
            "> [!NOTE]\n\
             > # Apollon 호출\n\
             >\n\
             > > Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전\n\
             >\n\
             > ## 지식 기록 2개\n\
             >\n\
             > - [결정] hive/setup: .hive/ 금지\n\
             > - [선호] a\\_b: \\*별\\* \\<태그> `code_span*` \\~/x\n\
             >\n\
             > 결과: 새로 기록 2, 같은 내용 있음 0"
        );
        for (actor, expected) in [
            ("Hades", "> [!CAUTION]\n> # Hades 호출"),
            ("Eileithyia", "> [!WARNING]\n> # Eileithyia 호출"),
            ("Athena", "> [!IMPORTANT]\n> # Athena 호출"),
            ("Hephaistos", "> [!IMPORTANT]\n> # Hephaistos 호출"),
            ("Aphrodite", "> [!IMPORTANT]\n> # Aphrodite 호출"),
            ("Artemis", "> [!TIP]\n> # Artemis 호출"),
            ("Demeter", "> [!TIP]\n> # Demeter 호출"),
            ("Apollon", "> [!NOTE]\n> # Apollon 호출"),
            ("Poseidon", "> [!NOTE]\n> # Poseidon 호출"),
            ("Aither", "> [!NOTE]\n> # Aither 호출"),
        ] {
            assert!(
                alert_markdown(&format!("{actor} 호출 · 작업 1개")).starts_with(expected),
                "{actor}"
            );
        }
        assert!(
            alert_markdown("Hive 호출 · 파일 변경 2개\n- a.md\n- b.md (실패: locked)\n결과: 변경 1, 건너뜀 0, 실패 1")
                .starts_with("> [!CAUTION]\n> **Hive 호출** · 파일 변경 2개")
        );
        assert!(
            alert_markdown("Hive called · change files: 2\n- a.md\n- b.md (skipped: modified)\nResult: changed 1, skipped 1")
                .starts_with("> [!WARNING]\n> **Hive called** · change files: 2")
        );
        assert_eq!(
            alert_markdown("Hive 호출 · 파일 변경 1개\n- a.md\n결과: 변경 1, 건너뜀 0"),
            "> [!NOTE]\n> **Hive 호출** · 파일 변경 1개\n>\n> - a.md\n>\n> 결과: 변경 1, 건너뜀 0"
        );
    }

    #[test]
    fn every_command_family_has_an_owner_or_is_explicitly_unassigned() {
        for family in crate::cli_help::COMMANDS.iter().map(|command| command.name) {
            assert!(
                actor_for(family).is_some() || UNASSIGNED_FAMILIES.contains(&family),
                "command family {family} has no sub-function owner in harness/subfunctions.toml"
            );
        }
    }
}
