//! What the user said about usage limits, for one session or for all (OV170-298).
//!
//! The monitor protects by default and the user decides last. Three choices are read here:
//! - a go-ahead: the user said to proceed, so automatic work starts past the line. It covers a
//!   crossed limit until its reset and every other limit until the 5-hour reset (5 hours when
//!   that is unknown). A refill before the reset ends it for that limit too. A used-up limit needs `--paid-ok`, the user's answer after hearing that
//!   paid usage may run;
//! - advice off, and the automatic limit off, each saved for every session or for this one.
//!
//! Session choices live in the reminder's session record in the user root, so they work in every
//! folder. A record that cannot be read is no choice.

use super::reminder;
use crate::usage_tools::reading::{self, Limit, ToolReading};
use crate::usage_tools::{judge_stored, load_config, parse_tool};
use crate::user_setup::UserSetupConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FIVE_HOURS: u64 = 5 * 60 * 60;

/// The user said to proceed.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct GoAhead {
    /// Crossed limits, each until its reset.
    #[serde(default)]
    crossed: BTreeMap<String, u64>,
    /// Every limit, until here.
    any_until: u64,
    /// The user also accepted going on with a used-up limit, until its reset.
    #[serde(default)]
    paid_until: u64,
    /// Limits of single models that had held work back, each until its reset (OV170-329).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    models: BTreeMap<String, ModelGoAhead>,
    /// The tool and the refill numbers of its limits when the user said so (OV170-329).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    host: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    refills: BTreeMap<String, u64>,
    /// Limits refilled since; `any_until` covers them no more.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    refilled: BTreeSet<String>,
}

/// An account limit that held automatic work of this session back.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct HeldLimit {
    pub(super) until: u64,
    /// The limit's refill number then; a later refill ends the note.
    pub(super) refills: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct ModelGoAhead {
    until: u64,
    /// The user also accepted going on with this limit used up.
    paid: bool,
}

/// One model's own limit that holds work back.
#[derive(Clone, Debug)]
pub(crate) struct ModelLimit {
    /// The host and the model family.
    pub(crate) key: String,
    pub(crate) resets_at: u64,
    pub(crate) used_up: bool,
}

impl GoAhead {
    pub(super) fn new(
        config: Option<&UserSetupConfig>,
        host: &str,
        stored: Option<&ToolReading>,
        paid_ok: bool,
        now: u64,
    ) -> Self {
        let five_hour_reset = stored
            .and_then(|reading| reading.limit(Limit::FiveHour))
            .map(|value| value.resets_at_unix_seconds)
            .filter(|at| *at > now && *at <= now + FIVE_HOURS);
        let mut crossed = BTreeMap::new();
        if let (Some(config), Some(stored), Some(tool)) = (config, stored, parse_tool(host)) {
            let view = crate::usage_control::AutoView::from_preferences(
                &config.usage_monitor,
                host,
                None,
                None,
            );
            for limit in Limit::ALL {
                let mut alone = stored.clone();
                alone.limits.retain(|name, _| name == limit.as_str());
                let held = judge_stored(config, tool, Some(&alone), &view, now)
                    .is_some_and(|decision| decision.block.is_some());
                if let Some(value) = stored.limit(limit).filter(|_| held) {
                    crossed.insert(limit.as_str().to_owned(), value.resets_at_unix_seconds);
                }
            }
        }
        let any_until = five_hour_reset.unwrap_or(now + FIVE_HOURS);
        let used_up_until = stored.and_then(|reading| {
            Limit::ALL
                .into_iter()
                .filter_map(|limit| reading.limit(limit))
                .filter(|value| {
                    value.remaining_percent <= 0.0 && value.resets_at_unix_seconds > now
                })
                .map(|value| value.resets_at_unix_seconds)
                .max()
        });
        Self {
            crossed,
            any_until,
            paid_until: if paid_ok {
                used_up_until.unwrap_or(any_until)
            } else {
                0
            },
            models: BTreeMap::new(),
            host: host.to_owned(),
            refills: BTreeMap::new(),
            refilled: BTreeSet::new(),
        }
    }

    /// Cover the account limits that refused work of this session until their resets, whichever
    /// line refused it, and remember the refill numbers `refills` of now.
    pub(super) fn with_limits(
        mut self,
        held: &BTreeMap<String, HeldLimit>,
        refills: BTreeMap<String, u64>,
    ) -> Self {
        for limit in Limit::ALL {
            let name = limit.as_str();
            let count = refills.get(name).copied().unwrap_or(0);
            if let Some(held) = held
                .get(&held_key(&self.host, limit))
                .filter(|held| held.refills == count)
            {
                let until = self.crossed.entry(name.to_owned()).or_insert(held.until);
                *until = held.until.max(*until);
                // Without a stored reading `any_until` was a guess; the refusal knew the reset.
                if limit == Limit::FiveHour && held.until < self.any_until {
                    if self.paid_until == self.any_until {
                        self.paid_until = held.until;
                    }
                    self.any_until = held.until;
                }
            }
        }
        self.refills = refills;
        self
    }

    pub(super) fn host(&self) -> &str {
        &self.host
    }

    /// End what a refill since then ended, as the reset would have: the go-ahead for that limit,
    /// and with the 5-hour limit also the one for every limit.
    pub(super) fn settle(&mut self, refills: &BTreeMap<String, u64>) {
        for limit in Limit::ALL {
            let name = limit.as_str();
            let count = refills.get(name).copied().unwrap_or(0);
            if self.refills.get(name).copied().unwrap_or(0) == count {
                continue;
            }
            self.refills.insert(name.to_owned(), count);
            let crossed = self.crossed.remove(name);
            let general = self.any_until;
            if limit == Limit::FiveHour {
                self.any_until = 0;
            } else {
                self.refilled.insert(name.to_owned());
            }
            // The answer about paid usage was for the used-up limit that is full again.
            if crossed == Some(self.paid_until)
                || (limit == Limit::FiveHour && self.paid_until <= general)
            {
                self.paid_until = 0;
            }
        }
    }

    /// Cover the model limits that held work of `host` back in this session until their resets.
    pub(super) fn with_models(
        mut self,
        host: &str,
        held: &BTreeMap<String, u64>,
        paid: bool,
    ) -> Self {
        self.models = held
            .iter()
            .filter(|(key, _)| key.split_once(':').is_some_and(|(owner, _)| owner == host))
            .map(|(key, until)| {
                let until = *until;
                (key.clone(), ModelGoAhead { until, paid })
            })
            .collect();
        self
    }

    /// Keep what an earlier go-ahead still covers.
    pub(super) fn merge(mut self, earlier: Option<Self>, now: u64) -> Self {
        let Some(earlier) = earlier.filter(|earlier| earlier.live(now)) else {
            return self;
        };
        self.any_until = self.any_until.max(earlier.any_until);
        self.paid_until = self.paid_until.max(earlier.paid_until);
        for (limit, until) in earlier.crossed {
            let kept = self.crossed.entry(limit).or_insert(until);
            *kept = until.max(*kept);
        }
        for (key, before) in earlier.models {
            let kept = self.models.entry(key).or_insert(before);
            if kept.until == before.until {
                kept.paid |= before.paid;
            }
        }
        self
    }

    pub(super) fn live(&self, now: u64) -> bool {
        self.any_until > now
            || self.crossed.values().any(|until| *until > now)
            || self.models.values().any(|model| model.until > now)
    }

    fn covers_model(&self, limit: &ModelLimit, now: u64) -> bool {
        self.covers(None, limit.used_up, now)
            || self
                .models
                .get(&limit.key)
                .is_some_and(|model| model.until > now && (!limit.used_up || model.paid))
    }

    /// `limit` is `None` when the refusal names no limit, such as a missing measurement.
    fn covers(&self, limit: Option<Limit>, used_up: bool, now: u64) -> bool {
        (!used_up || self.paid_until > now)
            && ((self.any_until > now
                && limit.is_none_or(|limit| !self.refilled.contains(limit.as_str())))
                || limit
                    .and_then(|limit| self.crossed.get(limit.as_str()))
                    .is_some_and(|until| *until > now))
    }

    pub(super) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "crossed_limits_until": self.crossed,
            "every_limit_until": self.any_until,
            "paid_until": self.paid_until,
            "model_limits_until": self
                .models
                .iter()
                .map(|(key, model)| (key.clone(), model.until))
                .collect::<BTreeMap<_, _>>(),
        })
    }
}

/// What the user switched off for one session.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Switches {
    /// `None` follows the saved setting of every session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) advice: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) automatic_limit: Option<bool>,
}

impl Switches {
    #[allow(clippy::trivially_copy_pass_by_ref)] // serde calls it by reference
    pub(super) const fn is_empty(&self) -> bool {
        self.advice.is_none() && self.automatic_limit.is_none()
    }

    pub(super) fn apply(&mut self, change: Self) {
        self.advice = change.advice.or(self.advice);
        self.automatic_limit = change.automatic_limit.or(self.automatic_limit);
    }
}

/// The choices in force for one session.
#[derive(Clone, Debug, Default)]
pub(crate) struct Choices {
    pub(crate) advice: bool,
    pub(crate) automatic_limit: bool,
    go_ahead: Option<GoAhead>,
}

impl Choices {
    pub(crate) fn read(
        config: &UserSetupConfig,
        user_root: &Path,
        session: Option<&str>,
        now: u64,
    ) -> Self {
        let prefs = &config.usage_monitor;
        let (switches, go_ahead) = session
            .and_then(|session| reminder::session_choices(user_root, session, now))
            .unwrap_or_default();
        Self {
            advice: switches.advice.unwrap_or_else(|| prefs.advice_on()),
            automatic_limit: switches
                .automatic_limit
                .unwrap_or_else(|| prefs.automatic_limit_on()),
            go_ahead,
        }
    }

    /// Whether the user lets automatic work start although `limit` holds it back.
    pub(crate) fn lets_start(&self, limit: Option<Limit>, used_up: bool, now: u64) -> bool {
        !self.automatic_limit
            || self
                .go_ahead
                .as_ref()
                .is_some_and(|go_ahead| go_ahead.covers(limit, used_up, now))
    }

    /// [`Self::lets_start`] for the own limit of one model.
    fn lets_model_start(&self, limit: &ModelLimit, now: u64) -> bool {
        !self.automatic_limit
            || self
                .go_ahead
                .as_ref()
                .is_some_and(|go_ahead| go_ahead.covers_model(limit, now))
    }
}

/// The choices for an automatic start checked by `hive usage authorize`.
pub(crate) fn read(user_root: Option<&Path>, session: &str, now: u64) -> Option<Choices> {
    let root = match user_root {
        Some(root) => root.to_path_buf(),
        None => crate::user_install::resolve_user_root_path().ok()?,
    };
    Some(Choices::read(
        &load_config(&root)?,
        &root,
        Some(session),
        now,
    ))
}

/// Whether the user lets work start on a model whose own limit holds it back. A refusal is noted,
/// so that a later go-ahead covers this limit until its reset.
pub(crate) fn model_may_start(
    user_root: Option<&Path>,
    session: &str,
    limit: &ModelLimit,
    now: u64,
) -> bool {
    if read(user_root, session, now).is_some_and(|choices| choices.lets_model_start(limit, now)) {
        return true;
    }
    if let Some(root) = user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
    {
        // Without the note a go-ahead still covers every limit until the 5-hour reset.
        let _ = reminder::note_model_limit(&root, session, limit, now);
    }
    false
}

/// An account limit whose pace holds a claim back (OV170-334).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PacedLimit {
    /// `None` when nobody knows its length.
    pub(crate) limit: Option<Limit>,
    pub(crate) resets_at: u64,
    pub(crate) used_up: bool,
}

/// Whether the user lets a claim start although the pace of `paced` holds it back. Without a
/// limit, such as at the monitor's own maximum of slots, only a go-ahead for every limit counts.
/// A refusal is noted like a crossed line, so a later go-ahead covers each limit until its reset.
pub(crate) fn paced_may_start(
    user_root: Option<&Path>,
    session: &str,
    host: &str,
    paced: &[PacedLimit],
    now: u64,
) -> bool {
    if read(user_root, session, now).is_some_and(|choices| {
        if paced.is_empty() {
            return choices.lets_start(None, false, now);
        }
        paced
            .iter()
            .all(|held| choices.lets_start(held.limit, held.used_up, now))
    }) {
        return true;
    }
    if let Some(root) = user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
    {
        let held = paced
            .iter()
            .filter_map(|held| Some((held.limit?, held.resets_at)))
            .collect::<Vec<_>>();
        // Without the note a go-ahead still covers every limit until the 5-hour reset.
        let _ = note_limits(&root, session, host, &held, now);
    }
    false
}

pub(super) fn held_key(host: &str, limit: Limit) -> String {
    format!("{host}:{}", limit.as_str())
}

/// Note the account limits that held automatic work of `host` back in this session, so that a
/// later go-ahead covers each until its reset. Of two resets for one limit the earlier counts.
pub(crate) fn note_limits(
    user_root: &Path,
    session: &str,
    host: &str,
    crossed: &[(Limit, u64)],
    now: u64,
) -> Result<(), crate::run::AdapterError> {
    if crossed.is_empty() {
        return Ok(());
    }
    let refills = reading::refills(user_root, host);
    let mut held: BTreeMap<String, HeldLimit> = BTreeMap::new();
    for (limit, until) in crossed {
        let note = held.entry(held_key(host, *limit)).or_insert(HeldLimit {
            until: *until,
            refills: refills.get(limit.as_str()).copied().unwrap_or(0),
        });
        note.until = note.until.min(*until);
    }
    reminder::note_limits(user_root, session, &held, now)
}

/// The command that records the user's go-ahead; `None` when the session id needs quoting.
pub(crate) fn command(host: &str, session: &str, used_up: bool) -> Option<String> {
    let command = reminder::continue_command(session)?;
    // `claude` is the default host.
    let host = match host {
        "claude" => String::new(),
        other => format!(" --host {other}"),
    };
    Some(format!(
        "{command}{host}{}",
        if used_up { " --paid-ok" } else { "" }
    ))
}

/// What the agent does first when usage pacing held an approved task back (OV170-461): record the
/// user's approval of the task and go on without a question.
pub(crate) fn approve_step(task_id: &str, korean: bool) -> String {
    let command = approve_command(task_id, korean);
    crate::bilingual::either(
        korean,
        format!("사용자가 이 작업의 계획, 설계, 구현 중 하나를 직접 승인했으면(검토와 수정도 같은 작업) 묻지 않기: `{command}`를 실행하고 같은 시작을 다시 하기"),
        format!("If the user approved this task in their own words (its plan, design or implementation; its review and fixes count too), do not ask: run `{command}` and start it again"),
    )
}

pub(crate) fn approve_command(task_id: &str, korean: bool) -> String {
    let plain = task_id
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.'));
    // An id that needs quoting is left for the agent to fill in.
    let task = if plain { task_id } else { "<task-id>" };
    let words = crate::bilingual::either(korean, "사용자가 한 말", "the user's words");
    format!("hive usage monitor approve --target <dir> --task {task} --approval \"<{words}>\"")
}

/// What the agent does after a refusal: obey the user, else ask once.
pub(crate) fn next_step(host: &str, session: &str, used_up: bool, korean: bool) -> String {
    let Some(command) = command(host, session, used_up) else {
        return String::new();
    };
    match (used_up, korean) {
        (false, true) => format!("사용자가 이 시작을 직접 시켰거나 그래도 진행하라고 했으면 그 말이 우선: `{command}`를 실행하고 같은 시작을 다시 하기. 아니면 남은 양을 알리고 진행할지 한 번만 묻기"),
        (false, false) => format!("If the user asked for this start or says to go ahead, their words win: run `{command}` and start it again. Otherwise tell them what is left and ask once whether to go ahead"),
        (true, true) => format!("한도를 다 써서 유료 사용이 될 수 있음을 사용자에게 한 번 알리고 진행할지 묻기. 그래도 진행하라고 하면 그 말이 우선: `{command}`를 실행하고 같은 시작을 다시 하기"),
        (true, false) => format!("Tell the user once that the limit is used up, so paid usage may run, and ask whether to go ahead. If they say so, their words win: run `{command}` and start it again"),
    }
}
