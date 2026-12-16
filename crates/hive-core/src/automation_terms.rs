//! Permanent refusal of Antigravity and the retired Gemini CLI as automated Hive workers.
//!
//! Maintainer decision (orchestrator design decisions 6 and 21). Google's Antigravity terms
//! (read 2026-12-16) forbid using Antigravity credentials such as OAuth tokens in third-party
//! software outside the official runtime and repurposing the harness as a raw model proxy, and
//! violations can suspend Antigravity access. The same terms allow calling the unmodified
//! harness from another harness or in headless CLI mode, but Hive has not qualified that use.
//! Hive therefore never uses `agy`, an Antigravity
//! subscription login or the retired Gemini CLI as a worker, subagent, delegate, reviewer,
//! critic, judge, dispatch or continuation target, or automatic re-invocation target.
//! Human-interactive Antigravity, Skill projection into its folders, `agy --version`,
//! `agy plugin` install management and Antigravity's own usage callback stay supported.

/// Shared English refusal reason.
pub const ANTIGRAVITY_AUTOMATION_REFUSAL: &str = "Antigravity/Gemini is never an automated Hive worker (maintainer decision): Google's Antigravity terms forbid using its credentials outside the official runtime (access suspension risk), and Hive has not qualified calling the unmodified CLI; use it directly yourself.";

/// Shared Korean refusal reason for Korean human output.
pub const ANTIGRAVITY_AUTOMATION_REFUSAL_KO: &str = "Antigravity·Gemini는 Hive 자동 작업자로 쓰지 않습니다(유지관리자 결정): Google Antigravity 약관이 공식 실행 환경 밖에서 그 자격 증명 사용을 금지하고(사용 정지 위험), Hive는 수정하지 않은 CLI 호출을 아직 검증하지 않았습니다. 직접 사용하세요.";

/// Return whether one host or provider name names Antigravity or the retired Gemini CLI.
#[must_use]
pub fn is_terms_restricted(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "gemini" | "antigravity" | "agy"
    )
}

/// Refuse one host or provider name used as an automated target.
///
/// # Errors
///
/// Returns the shared refusal reason when `name` is Antigravity or Gemini.
pub fn refuse_automated(name: &str) -> Result<(), String> {
    if is_terms_restricted(name) {
        Err(ANTIGRAVITY_AUTOMATION_REFUSAL.to_owned())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_and_gemini_are_refused_and_others_are_not() {
        for name in ["gemini", "antigravity", "agy", " Antigravity "] {
            assert!(is_terms_restricted(name));
            assert_eq!(
                refuse_automated(name).unwrap_err(),
                ANTIGRAVITY_AUTOMATION_REFUSAL
            );
        }
        for name in ["codex", "claude", ""] {
            assert!(refuse_automated(name).is_ok());
        }
    }
}
