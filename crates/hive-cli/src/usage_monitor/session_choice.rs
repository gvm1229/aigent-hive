//! What the user said about usage limits, for one session or for all (OV170-298).
//!
//! The monitor protects by default and the user decides last. Three choices are read here:
//! - a go-ahead: the user said to proceed, so automatic work starts past the line. It covers a
//!   crossed limit until its reset and every other limit until the 5-hour reset (5 hours when
//!   that is unknown). A used-up limit needs `--paid-ok`, the user's answer after hearing that
//!   paid usage may run;
//! - advice off, and the automatic limit off, each saved for every session or for this one.
//!
//! Session choices live in the reminder's session record in the user root, so they work in every
//! folder. A record that cannot be read is no choice.

use super::reminder;
use crate::usage_tools::reading::{Limit, ToolReading};
use crate::usage_tools::{judge_stored, load_config, parse_tool};
use crate::user_setup::UserSetupConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// Limits a claim noted as holding work back, each until its reset: a single model's own
    /// limit (OV170-329), or an account limit spent too fast (OV170-334).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    noted: BTreeMap<String, NotedGoAhead>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct NotedGoAhead {
    until: u64,
    /// The user also accepted going on with this limit used up.
    paid: bool,
}

/// One limit that holds a claim back.
#[derive(Clone, Debug)]
pub(crate) struct HeldLimit {
    key: String,
    /// The account limit this is, whose crossed line a go-ahead may already cover.
    account: Option<Limit>,
    pub(crate) resets_at: u64,
    pub(crate) used_up: bool,
}

/// Ends the key of a 5-hour account limit.
const FIVE_HOUR_KEY: &str = "#five-hour";

impl HeldLimit {
    /// One model's own limit.
    pub(crate) fn model(host: &str, family: &str, resets_at: u64, used_up: bool) -> Self {
        Self {
            key: format!("{host}:{family}"),
            account: None,
            resets_at,
            used_up,
        }
    }

    /// An account limit; `name` tells its pools apart and `limit` is its length, when known.
    pub(crate) fn account(
        host: &str,
        name: &str,
        limit: Option<Limit>,
        resets_at: u64,
        used_up: bool,
    ) -> Self {
        let length = match limit {
            Some(Limit::FiveHour) => FIVE_HOUR_KEY,
            Some(Limit::Weekly) => "#long",
            None => "#unknown",
        };
        Self {
            key: format!("{host}:account/{name}{length}"),
            account: limit,
            resets_at,
            used_up,
        }
    }

    /// What the session record keeps of it.
    pub(super) fn note(&self) -> (&str, u64) {
        (&self.key, self.resets_at)
    }
}

impl GoAhead {
    pub(super) fn new(
        config: Option<&UserSetupConfig>,
        host: &str,
        stored: Option<&ToolReading>,
        noted: &BTreeMap<String, u64>,
        paid_ok: bool,
        now: u64,
    ) -> Self {
        let owned = |key: &str| key.split_once(':').is_some_and(|(owner, _)| owner == host);
        let five_hour_reset = stored
            .and_then(|reading| reading.limit(Limit::FiveHour))
            .map(|value| value.resets_at_unix_seconds)
            .or_else(|| {
                // A session whose reading no other screen stored still told a claim the reset.
                noted
                    .iter()
                    .filter(|(key, _)| owned(key) && key.ends_with(FIVE_HOUR_KEY))
                    .map(|(_, until)| *until)
                    .min()
            })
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
            noted: noted
                .iter()
                .filter(|(key, _)| owned(key))
                .map(|(key, until)| {
                    let until = *until;
                    (
                        key.clone(),
                        NotedGoAhead {
                            until,
                            paid: paid_ok,
                        },
                    )
                })
                .collect(),
        }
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
        for (key, before) in earlier.noted {
            let kept = self.noted.entry(key).or_insert(before);
            if kept.until == before.until {
                kept.paid |= before.paid;
            }
        }
        self
    }

    pub(super) fn live(&self, now: u64) -> bool {
        self.any_until > now
            || self.crossed.values().any(|until| *until > now)
            || self.noted.values().any(|noted| noted.until > now)
    }

    fn covers_held(&self, limit: &HeldLimit, now: u64) -> bool {
        self.covers(limit.account, limit.used_up, now)
            || self
                .noted
                .get(&limit.key)
                .is_some_and(|noted| noted.until > now && (!limit.used_up || noted.paid))
    }

    /// `limit` is `None` when the refusal names no limit, such as a missing measurement.
    fn covers(&self, limit: Option<Limit>, used_up: bool, now: u64) -> bool {
        (!used_up || self.paid_until > now)
            && (self.any_until > now
                || limit
                    .and_then(|limit| self.crossed.get(limit.as_str()))
                    .is_some_and(|until| *until > now))
    }

    pub(super) fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "crossed_limits_until": self.crossed,
            "every_limit_until": self.any_until,
            "paid_until": self.paid_until,
            "noted_limits_until": self
                .noted
                .iter()
                .map(|(key, noted)| (key.clone(), noted.until))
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

    /// [`Self::lets_start`] for the limits that hold a claim back. Without one, such as at the
    /// monitor's own maximum of slots, only a go-ahead for every limit counts.
    fn lets_claim(&self, limits: &[HeldLimit], now: u64) -> bool {
        if limits.is_empty() {
            return self.lets_start(None, false, now);
        }
        !self.automatic_limit
            || self
                .go_ahead
                .as_ref()
                .is_some_and(|go_ahead| limits.iter().all(|limit| go_ahead.covers_held(limit, now)))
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

/// Whether the user lets a claim start although `limits` hold it back. A refusal notes them, so
/// that a later go-ahead covers each until its reset.
pub(crate) fn may_claim(
    user_root: Option<&Path>,
    session: &str,
    limits: &[HeldLimit],
    now: u64,
) -> bool {
    if read(user_root, session, now).is_some_and(|choices| choices.lets_claim(limits, now)) {
        return true;
    }
    if limits.is_empty() {
        return false;
    }
    if let Some(root) = user_root
        .map(Path::to_path_buf)
        .or_else(|| crate::user_install::resolve_user_root_path().ok())
    {
        // Without the note a go-ahead still covers every limit until the 5-hour reset.
        let _ = reminder::note_limits(&root, session, limits, now);
    }
    false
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
