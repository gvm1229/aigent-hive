//! The single-use permit for the review right before a stable release (OV170-343, ADR-0035).
//!
//! No agent of the commanding session runs on tier 1. The one exception is the pre-stable
//! review, and only a permit recorded after the user approved it lets one such start through.
//! This module holds the record shapes and the pure judgment; the CLI reads and writes them in
//! the slot record's `permits/` folder:
//!
//! - `<id>.json`: the permit. It keeps only the digest of its token, like a slot ticket.
//! - `<id>.used.json`: created once by the gate that let the start through. The file system
//!   creates it for one caller only, so of two starts at once one wins.
//! - `<id>.started.json`: the start of a slot that `claim` reserved with the permit, once.

use crate::sha256_digest;
use serde::{Deserialize, Serialize};

pub const PERMIT_FOLDER: &str = "permits";
/// The only purpose a permit is recorded for.
pub const PRE_STABLE_REVIEW: &str = "pre-stable-review";
/// A permit nobody used ends after one hour.
pub const PERMIT_SECONDS: u64 = 60 * 60;
/// The brief's line: `hive-review-permit: <purpose> <version> <token>`.
pub const BRIEF_LINE: &str = "hive-review-permit:";
const TOKEN_PREFIX: &str = "hive-permit.v1.";

/// `permits/<id>.json`: what was approved, by whom it was recorded and until when it holds.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewPermit {
    pub schema_version: u8,
    pub id: String,
    pub purpose: String,
    pub product_version: String,
    /// The digest of the token; the token itself is never stored.
    pub token_digest: String,
    pub generation: u32,
    pub host: String,
    pub session_id: String,
    pub process_id: u32,
    /// The user's own words, as the commanding session quoted them. Hive cannot verify them.
    pub approval: String,
    pub recorded_at_unix_seconds: u64,
    pub expires_at_unix_seconds: u64,
}

/// `permits/<id>.used.json` and `permits/<id>.started.json`: the one start.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermitUse {
    pub schema_version: u8,
    pub id: String,
    /// `start-hook` or `slot-claim`.
    pub gate: String,
    pub host: String,
    pub session_id: String,
    pub model: String,
    pub used_at_unix_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// The reservation `claim` made with the permit; its ticket starts the reviewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_digest: Option<String>,
}

/// What a start, a claim or a model question shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Presented {
    pub purpose: String,
    pub product_version: String,
    pub token: String,
}

/// Why a presented permit lets nothing through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PermitProblem {
    /// Not a permit, or none that was ever recorded here.
    Invalid,
    /// The purpose of the start.
    Purpose(String),
    /// The recorded version and the presented one.
    Version(String, String),
    /// Recorded by an older generation than this one.
    Stale(u32),
    Used,
    Expired,
    /// A worker or subagent, not the commanding session itself.
    NotOwner,
    /// A start tool that cannot use a permit.
    Route,
    Unreadable,
}

impl PermitProblem {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Invalid => "hive.review-permit-invalid",
            Self::Purpose(_) => "hive.review-permit-purpose",
            Self::Version(..) => "hive.review-permit-version",
            Self::Stale(_) => "hive.review-permit-stale",
            Self::Used => "hive.review-permit-used",
            Self::Expired => "hive.review-permit-expired",
            Self::NotOwner => "hive.review-permit-not-owner",
            Self::Route => "hive.review-permit-route",
            Self::Unreadable => "hive.review-permit-unreadable",
        }
    }

    #[must_use]
    pub fn say(&self, korean: bool) -> String {
        if korean {
            match self {
                Self::Invalid => "기록된 검토 허가가 아님".to_owned(),
                Self::Purpose(purpose) => {
                    format!("이 허가는 `{PRE_STABLE_REVIEW}` 전용이며 `{purpose}`에는 쓸 수 없음")
                }
                Self::Version(recorded, presented) => {
                    format!("허가의 버전은 {recorded}, 시작하려는 검토의 버전은 {presented}")
                }
                Self::Stale(current) => {
                    format!("지난 지휘 세대가 기록한 허가임(지금은 {current}세대)")
                }
                Self::Used => "이미 한 번 쓴 허가임".to_owned(),
                Self::Expired => "기한이 지난 허가임".to_owned(),
                Self::NotOwner => {
                    "작업자나 하위 에이전트는 검토 허가를 기록하거나 쓸 수 없음".to_owned()
                }
                Self::Route => "이 시작 도구로는 검토 허가를 쓸 수 없고, 허가는 그대로 남음. 1등급 모델 하나를 지정한 새 하위 에이전트나 새 로컬 세션으로 시작할 것".to_owned(),
                Self::Unreadable => "허가 기록을 읽거나 쓰지 못함".to_owned(),
            }
        } else {
            match self {
                Self::Invalid => "it is not a review permit recorded here".to_owned(),
                Self::Purpose(purpose) => {
                    format!("the permit is only for `{PRE_STABLE_REVIEW}`, not `{purpose}`")
                }
                Self::Version(recorded, presented) => {
                    format!("the permit is for version {recorded}, and this review names {presented}")
                }
                Self::Stale(current) => format!(
                    "an older generation recorded the permit; generation {current} commands now"
                ),
                Self::Used => "the permit was already used once".to_owned(),
                Self::Expired => "the permit has expired".to_owned(),
                Self::NotOwner => {
                    "a worker or subagent can neither record nor use a review permit".to_owned()
                }
                Self::Route => "this start tool cannot use a review permit, which stays unused. Start a new subagent or a new local session that names one tier 1 model".to_owned(),
                Self::Unreadable => "the permit record could not be read or written".to_owned(),
            }
        }
    }
}

/// `hive-permit.v1.<32 lowercase hex digits>`.
#[must_use]
pub fn render_token(nonce: &str) -> String {
    format!("{TOKEN_PREFIX}{nonce}")
}

/// The digest stored in place of the token and the permit's ID, or `None` for another shape.
#[must_use]
pub fn token_names(token: &str) -> Option<(String, String)> {
    let nonce = token.strip_prefix(TOKEN_PREFIX)?;
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if nonce.len() != 32 || !nonce.bytes().all(hex) {
        return None;
    }
    let digest = sha256_digest(token.as_bytes());
    let id = digest.trim_start_matches("sha256:").get(..16)?.to_owned();
    Some((digest, id))
}

/// A stable version: three numbers without a leading zero, nothing after them.
#[must_use]
pub fn is_stable_version(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            (1..=9).contains(&part.len())
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
}

impl Presented {
    /// The permit line of a brief. `None`: the brief shows no permit.
    #[must_use]
    pub fn in_brief(brief: &str) -> Option<Result<Self, PermitProblem>> {
        let mut lines = brief
            .lines()
            .filter_map(|line| line.trim().strip_prefix(BRIEF_LINE));
        let line = lines.next()?;
        let words: Vec<&str> = line.split_whitespace().collect();
        Some(match (words.as_slice(), lines.next()) {
            ([purpose, version, token], None) => Ok(Self {
                purpose: (*purpose).to_owned(),
                product_version: (*version).to_owned(),
                token: (*token).to_owned(),
            }),
            _ => Err(PermitProblem::Invalid),
        })
    }

    /// The line a brief carries.
    #[must_use]
    pub fn brief_line(&self) -> String {
        format!(
            "{BRIEF_LINE} {} {} {}",
            self.purpose, self.product_version, self.token
        )
    }
}

impl ReviewPermit {
    /// Whether this permit covers what is presented in `generation` at `now`.
    ///
    /// # Errors
    /// Names the first reason it does not.
    pub fn judge(
        &self,
        presented: &Presented,
        generation: u32,
        used: bool,
        now: u64,
    ) -> Result<(), PermitProblem> {
        let digest = token_names(&presented.token).map(|(digest, _)| digest);
        if self.schema_version != 1 || digest.as_ref() != Some(&self.token_digest) {
            return Err(PermitProblem::Invalid);
        }
        if presented.purpose != PRE_STABLE_REVIEW || self.purpose != PRE_STABLE_REVIEW {
            return Err(PermitProblem::Purpose(presented.purpose.clone()));
        }
        if self.product_version != presented.product_version {
            return Err(PermitProblem::Version(
                self.product_version.clone(),
                presented.product_version.clone(),
            ));
        }
        if used {
            return Err(PermitProblem::Used);
        }
        if self.generation != generation {
            return Err(PermitProblem::Stale(generation));
        }
        if now >= self.expires_at_unix_seconds {
            return Err(PermitProblem::Expired);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permit() -> (ReviewPermit, Presented) {
        let token = render_token(&"ab".repeat(16));
        let (token_digest, id) = token_names(&token).unwrap();
        let permit = ReviewPermit {
            schema_version: 1,
            id,
            purpose: PRE_STABLE_REVIEW.to_owned(),
            product_version: "0.17.0".to_owned(),
            token_digest,
            generation: 2,
            host: "claude".to_owned(),
            session_id: "s".to_owned(),
            process_id: 1,
            approval: "yes".to_owned(),
            recorded_at_unix_seconds: 100,
            expires_at_unix_seconds: 100 + PERMIT_SECONDS,
        };
        let presented = Presented {
            purpose: PRE_STABLE_REVIEW.to_owned(),
            product_version: "0.17.0".to_owned(),
            token,
        };
        (permit, presented)
    }

    #[test]
    fn a_permit_covers_one_version_purpose_generation_and_hour() {
        let (permit, shown) = permit();
        let judge = |shown: &Presented, generation, used, now| {
            permit
                .judge(shown, generation, used, now)
                .map_err(|problem| problem.code())
        };
        assert_eq!(judge(&shown, 2, false, 100), Ok(()));
        let last = 100 + PERMIT_SECONDS;
        assert_eq!(judge(&shown, 2, false, last - 1), Ok(()));
        for (change, generation, used, now, code) in [
            ("", 2, false, last, "hive.review-permit-expired"),
            ("", 2, true, 100, "hive.review-permit-used"),
            ("", 3, false, 100, "hive.review-permit-stale"),
            ("purpose", 2, false, 100, "hive.review-permit-purpose"),
            ("version", 2, false, 100, "hive.review-permit-version"),
            ("token", 2, false, 100, "hive.review-permit-invalid"),
        ] {
            let mut shown = shown.clone();
            match change {
                "purpose" => shown.purpose = "coding".to_owned(),
                "version" => shown.product_version = "0.18.0".to_owned(),
                "token" => shown.token = render_token(&"cd".repeat(16)),
                _ => {}
            }
            assert_eq!(judge(&shown, generation, used, now), Err(code));
        }
    }

    #[test]
    fn a_brief_shows_a_permit_only_on_its_own_line() {
        let (_, shown) = permit();
        let line = shown.brief_line();
        assert_eq!(
            Presented::in_brief(&format!("Review.\n  {line}\nGo.")),
            Some(Ok(shown))
        );
        assert_eq!(Presented::in_brief(&format!("Use {line}")), None);
        for bad in [
            format!("{line}\n{line}"),
            format!("{line} more"),
            BRIEF_LINE.to_owned(),
        ] {
            assert_eq!(
                Presented::in_brief(&bad),
                Some(Err(PermitProblem::Invalid)),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_stable_versions_and_whole_tokens_count() {
        assert!(is_stable_version("0.17.0"));
        for bad in [
            "0.17",
            "0.17.0-test.1",
            "v0.17.0",
            "0.017.0",
            "0.17.0.1",
            "",
        ] {
            assert!(!is_stable_version(bad), "{bad}");
        }
        for bad in ["hive-permit.v1.ab", "hive-slot.v1.1.1.ab", ""] {
            assert_eq!(token_names(bad), None, "{bad}");
        }
    }
}
