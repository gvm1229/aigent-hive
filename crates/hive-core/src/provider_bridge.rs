//! Provider availability and cross-provider bridges (OV170-163).
//!
//! Hive uses another provider only when three checks pass right before use, in this order:
//! the person declared the provider in setup, a confirmed bridge exists from the current host,
//! and that bridge's official status check passed. A later check never runs when an earlier one
//! fails, so an undeclared provider or an unconfirmed bridge is never called. Any failure falls
//! back to a fresh session of the same provider; it is never a reason to stop.
//!
//! The bridge table is re-checked against the original sources in
//! `docs/research/overhaul/OV170-163.md`.

use serde::Serialize;

/// How far a bridge has been confirmed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BridgeStatus {
    /// Official documentation and an installed bridge; usable after its status check.
    Confirmed,
    /// Documentation only, third-party only, or nothing found. Never used.
    Unconfirmed,
    /// Hive must not drive this direction automatically. Never used.
    Forbidden,
}

/// One direction from a host to another provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct Bridge {
    pub from: &'static str,
    pub to: &'static str,
    pub means: &'static str,
    pub status: BridgeStatus,
}

/// The bridge table. A new bridge becomes confirmed only with official documentation and one
/// recorded real call.
pub const BRIDGES: &[Bridge] = &[
    Bridge {
        from: "claude",
        to: "codex",
        means: "openai/codex-plugin-cc (local Codex CLI; status check /codex:setup)",
        status: BridgeStatus::Confirmed,
    },
    Bridge {
        from: "codex",
        to: "claude",
        means:
            "no official means; third-party plugins call claude -p, which this repository forbids",
        status: BridgeStatus::Unconfirmed,
    },
    Bridge {
        from: "antigravity",
        to: "claude",
        means: "Claude models in the Antigravity model picker (documentation only; OV170-160)",
        status: BridgeStatus::Unconfirmed,
    },
    Bridge {
        from: "antigravity",
        to: "codex",
        means: "none found",
        status: BridgeStatus::Unconfirmed,
    },
    Bridge {
        from: "claude",
        to: "antigravity",
        means: "Hive never drives Antigravity automatically",
        status: BridgeStatus::Forbidden,
    },
    Bridge {
        from: "codex",
        to: "antigravity",
        means: "Hive never drives Antigravity automatically",
        status: BridgeStatus::Forbidden,
    },
];

/// The bridge from `from` to `to`, if the table names one.
#[must_use]
pub fn bridge(from: &str, to: &str) -> Option<&'static Bridge> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.from == from && bridge.to == to)
}

/// The check that failed first; also the `failed_check` value in reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailedCheck {
    /// The person did not declare the provider (or the project narrowed it away).
    ProviderNotDeclared,
    /// No confirmed bridge from the current host.
    BridgeUnconfirmed,
    /// The bridge's official status check failed or was not supplied.
    StatusCheckFailed,
}

impl FailedCheck {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProviderNotDeclared => "provider-not-declared",
            Self::BridgeUnconfirmed => "bridge-unconfirmed",
            Self::StatusCheckFailed => "status-check-failed",
        }
    }
}

/// What to do for one role whose provider may differ from the current host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    /// The role's provider is the current host; no bridge is involved.
    SameProvider,
    /// All three checks passed; the bridge may be used.
    CrossProvider { bridge: &'static Bridge },
    /// Use a fresh session of the current host's provider and report one line. Never a stop.
    Fallback {
        failed_check: FailedCheck,
        reason: String,
    },
}

/// Declared providers after a project's narrowing: the project may only remove providers.
/// `None` means nothing was declared; a list that holds `none` declares no provider, even
/// when it wrongly mixes `none` with a provider, so a malformed list never widens use.
#[must_use]
pub fn effective_providers(user: Option<&[String]>, project: Option<&[String]>) -> Vec<String> {
    let declared = |list: Option<&[String]>| -> Option<Vec<String>> {
        list.map(|items| {
            if items.iter().any(|item| item == "none") {
                Vec::new()
            } else {
                items.to_vec()
            }
        })
    };
    let user = declared(user).unwrap_or_default();
    match declared(project) {
        Some(project) => user
            .into_iter()
            .filter(|item| project.contains(item))
            .collect(),
        None => user,
    }
}

/// Decide for one cross-provider use. `status_check` runs only when the provider is declared
/// and a confirmed bridge exists, so an undeclared provider or an unconfirmed bridge is never
/// called.
pub fn decide(
    host: &str,
    provider: &str,
    declared: &[String],
    status_check: impl FnOnce() -> Result<(), String>,
) -> Decision {
    if host == provider {
        return Decision::SameProvider;
    }
    if !declared.iter().any(|item| item == provider) {
        return Decision::Fallback {
            failed_check: FailedCheck::ProviderNotDeclared,
            reason: format!("{provider} is not declared in setup (available_providers)"),
        };
    }
    let Some(bridge) = bridge(host, provider).filter(|b| b.status == BridgeStatus::Confirmed)
    else {
        return Decision::Fallback {
            failed_check: FailedCheck::BridgeUnconfirmed,
            reason: format!("no confirmed bridge from {host} to {provider}"),
        };
    };
    match status_check() {
        Ok(()) => Decision::CrossProvider { bridge },
        Err(error) => Decision::Fallback {
            failed_check: FailedCheck::StatusCheckFailed,
            reason: error,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn an_undeclared_provider_is_never_called_even_with_a_bridge() {
        let calls = Cell::new(0);
        for declared in [list(&[]), list(&["claude"])] {
            let decision = decide("claude", "codex", &declared, || {
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert!(matches!(
                decision,
                Decision::Fallback {
                    failed_check: FailedCheck::ProviderNotDeclared,
                    ..
                }
            ));
        }
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn an_unconfirmed_bridge_is_never_called() {
        let calls = Cell::new(0);
        for (host, provider) in [
            ("codex", "claude"),
            ("antigravity", "claude"),
            ("antigravity", "codex"),
        ] {
            let decision = decide(host, provider, &list(&["claude", "codex"]), || {
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert!(matches!(
                decision,
                Decision::Fallback {
                    failed_check: FailedCheck::BridgeUnconfirmed,
                    ..
                }
            ));
        }
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn a_failed_status_check_falls_back_to_the_same_provider() {
        let decision = decide("claude", "codex", &list(&["codex"]), || {
            Err("Codex is not logged in".to_owned())
        });
        assert_eq!(
            decision,
            Decision::Fallback {
                failed_check: FailedCheck::StatusCheckFailed,
                reason: "Codex is not logged in".to_owned(),
            }
        );
    }

    #[test]
    fn a_declared_confirmed_and_checked_bridge_is_used() {
        let decision = decide("claude", "codex", &list(&["codex"]), || Ok(()));
        assert!(matches!(decision, Decision::CrossProvider { bridge } if bridge.to == "codex"));
        assert_eq!(
            decide("codex", "codex", &[], || unreachable!()),
            Decision::SameProvider
        );
    }

    #[test]
    fn only_the_claude_to_codex_bridge_is_confirmed() {
        let confirmed: Vec<_> = BRIDGES
            .iter()
            .filter(|bridge| bridge.status == BridgeStatus::Confirmed)
            .map(|bridge| (bridge.from, bridge.to))
            .collect();
        assert_eq!(confirmed, [("claude", "codex")]);
        assert!(BRIDGES
            .iter()
            .filter(|bridge| bridge.to == "antigravity")
            .all(|bridge| bridge.status == BridgeStatus::Forbidden));
    }

    #[test]
    fn a_project_only_narrows_the_declared_providers() {
        let user = list(&["claude", "codex"]);
        assert_eq!(effective_providers(Some(&user), None), user);
        assert_eq!(
            effective_providers(Some(&user), Some(&list(&["codex"]))),
            list(&["codex"])
        );
        assert_eq!(
            effective_providers(Some(&user), Some(&list(&["none"]))),
            Vec::<String>::new()
        );
        assert_eq!(
            effective_providers(Some(&list(&["none"])), Some(&user)),
            Vec::<String>::new()
        );
        assert_eq!(effective_providers(None, Some(&user)), Vec::<String>::new());
    }

    #[test]
    fn a_list_that_mixes_none_with_a_provider_declares_nothing() {
        let user = list(&["claude", "codex"]);
        assert_eq!(
            effective_providers(Some(&user), Some(&list(&["none", "codex"]))),
            Vec::<String>::new()
        );
        assert_eq!(
            effective_providers(Some(&list(&["codex", "none"])), None),
            Vec::<String>::new()
        );
    }
}
