//! Read v1 selections without changing their meaning; write the selected policy version.

use super::{DiscordNoticePreferences, SelectedHost};
use crate::usage_tools::reading::Limit;
use hive_core::preferences::{
    HostUsageWindows, MidwayPreferences, PreflightPreferences, ToolUsageLimits, UsageMonitorPolicy,
};
use hive_core::usage_policy::auto::{
    AutoOverrides, AutoSettings, FloorSource, WeeklyFloor, DEFAULT_AUTO_SETTINGS,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

// Each bool is a stored setting with its own wire key, not a state machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UsageMonitorPreferences {
    // These two fields retain the original v1 declarations. V2 callers use the policy methods.
    pub(crate) enabled: bool,
    pub(crate) quota_reset_enabled: bool,
    pub(crate) policy: Option<UsageMonitorPolicy>,
    pub(crate) threshold_remaining_percent: u8,
    pub(crate) codexbar_fallback_enabled: bool,
    pub(crate) popup_enabled: Option<bool>,
    pub(crate) discord: DiscordNoticePreferences,
    pub(crate) project_overrides: BTreeMap<String, u8>,
    /// Per-host window choices. A host without an entry keeps the single legacy threshold.
    pub(crate) host_windows: BTreeMap<SelectedHost, HostUsageWindows>,
    /// Per-tool 5-hour and weekly floors (OV170-053 fix 3). A tool without an entry reads its
    /// floors from `host_windows` or the single legacy threshold.
    pub(crate) tools: BTreeMap<SelectedHost, ToolUsageLimits>,
    /// Ceiling of automatic slots when the only measurement is an agent relay (OV170-175,
    /// 1–2). `None` uses the default of 2.
    pub(crate) relayed_max_slots: Option<u8>,
    /// Hours a structural-unavailability exception lasts (OV170-173, 1–24). `None` uses 12.
    pub(crate) structural_exception_hours: Option<u8>,
    /// Stored `auto` settings over the product defaults.
    pub(crate) auto: Option<AutoOverrides>,
    /// The wrap-up reminder's choices (OV170-258). `None` uses the defaults.
    pub(crate) wrap_up_reminder: Option<WrapUpReminder>,
    /// Advice, notices to the session and the wrap-up reminder (OV170-298). `None` is on.
    pub(crate) advice_enabled: Option<bool>,
    /// Whether a crossed line holds back new automatic work. `None` is on.
    pub(crate) automatic_limit_enabled: Option<bool>,
}

/// When Hive asks the AI agent to slow down, wrap up or ask about paid usage.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WrapUpReminder {
    /// Stages 1 and 2.
    pub(crate) early_enabled: bool,
    /// Stage 3, once the included quota is used up.
    pub(crate) paid_enabled: bool,
    pub(crate) slow_down_remaining_percent: u8,
    pub(crate) wrap_up_remaining_percent: u8,
    pub(crate) apps: Vec<SelectedHost>,
}

impl Default for WrapUpReminder {
    fn default() -> Self {
        Self {
            early_enabled: true,
            paid_enabled: true,
            slow_down_remaining_percent: 20,
            // Not 0: with paid usage off the app no longer answers there.
            wrap_up_remaining_percent: 3,
            // The other apps join after their real check.
            apps: vec![SelectedHost::Claude],
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WirePreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    threshold_remaining_percent: u8,
    #[serde(default)]
    codexbar_fallback_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    popup_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quota_reset_enabled: Option<bool>,
    #[serde(default)]
    discord: DiscordNoticePreferences,
    #[serde(default)]
    project_overrides: BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    host_windows: BTreeMap<SelectedHost, HostUsageWindows>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tools: BTreeMap<SelectedHost, ToolUsageLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    monitor_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warnings_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preflight: Option<PreflightPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    midway: Option<MidwayPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relayed_max_slots: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    structural_exception_hours: Option<u8>,
    #[serde(
        default,
        skip_serializing_if = "AutoOverrides::is_absent",
        deserialize_with = "AutoOverrides::read_layer"
    )]
    auto: Option<AutoOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wrap_up_reminder: Option<WrapUpReminder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    advice_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automatic_limit_enabled: Option<bool>,
}

impl<'de> Deserialize<'de> for UsageMonitorPreferences {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = WirePreferences::deserialize(deserializer)?;
        let policy = match (
            wire.monitor_enabled,
            wire.warnings_enabled,
            wire.preflight,
            wire.midway,
        ) {
            (None, None, None, None) => None,
            (Some(monitor_enabled), Some(warnings_enabled), Some(preflight), Some(midway)) => {
                if wire.enabled.is_some() || wire.quota_reset_enabled.is_some() {
                    return Err(serde::de::Error::custom(
                        "usage preferences cannot mix v1 flags with a v2 policy",
                    ));
                }
                Some(UsageMonitorPolicy {
                    monitor_enabled,
                    warnings_enabled,
                    preflight,
                    midway,
                })
            }
            _ => {
                return Err(serde::de::Error::custom(
                    "v2 usage preferences require master, warnings, preflight, and midway controls",
                ));
            }
        };
        if let Some(slots) = wire.relayed_max_slots {
            hive_core::usage_policy::relay::validate_relayed_max_slots(slots).map_err(|_| {
                serde::de::Error::custom("usage_monitor.relayed_max_slots must be 1, 2 or 3")
            })?;
        }
        if wire
            .structural_exception_hours
            .is_some_and(|hours| !(1..=24).contains(&hours))
        {
            return Err(serde::de::Error::custom(
                "usage_monitor.structural_exception_hours must be 1 to 24",
            ));
        }
        if let Some(auto) = &wire.auto {
            auto.validate().map_err(serde::de::Error::custom)?;
        }
        if wire.wrap_up_reminder.as_ref().is_some_and(|reminder| {
            [
                reminder.slow_down_remaining_percent,
                reminder.wrap_up_remaining_percent,
            ]
            .iter()
            .any(|percent| !(1..=99).contains(percent))
        }) {
            return Err(serde::de::Error::custom(
                "usage_monitor.wrap_up_reminder percentages must be 1 to 99",
            ));
        }
        let popup_enabled = wire
            .popup_enabled
            .or_else(|| policy.is_some().then_some(false));
        Ok(Self {
            enabled: wire.enabled.unwrap_or(false),
            quota_reset_enabled: wire.quota_reset_enabled.unwrap_or(true),
            policy,
            threshold_remaining_percent: wire.threshold_remaining_percent,
            codexbar_fallback_enabled: wire.codexbar_fallback_enabled,
            popup_enabled,
            discord: wire.discord,
            project_overrides: wire.project_overrides,
            host_windows: wire.host_windows,
            tools: wire.tools,
            relayed_max_slots: wire.relayed_max_slots,
            structural_exception_hours: wire.structural_exception_hours,
            auto: wire.auto,
            wrap_up_reminder: wire.wrap_up_reminder,
            advice_enabled: wire.advice_enabled,
            automatic_limit_enabled: wire.automatic_limit_enabled,
        })
    }
}

impl Serialize for UsageMonitorPreferences {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WirePreferences {
            enabled: self.policy.is_none().then_some(self.enabled),
            threshold_remaining_percent: self.threshold_remaining_percent,
            codexbar_fallback_enabled: self.codexbar_fallback_enabled,
            popup_enabled: self.popup_enabled,
            quota_reset_enabled: self.policy.is_none().then_some(self.quota_reset_enabled),
            discord: self.discord.clone(),
            project_overrides: self.project_overrides.clone(),
            host_windows: self.host_windows.clone(),
            tools: self.tools.clone(),
            monitor_enabled: self.policy.as_ref().map(|policy| policy.monitor_enabled),
            warnings_enabled: self.policy.as_ref().map(|policy| policy.warnings_enabled),
            preflight: self.policy.as_ref().map(|policy| policy.preflight.clone()),
            midway: self.policy.as_ref().map(|policy| policy.midway.clone()),
            relayed_max_slots: self.relayed_max_slots,
            structural_exception_hours: self.structural_exception_hours,
            auto: self.auto,
            wrap_up_reminder: self.wrap_up_reminder.clone(),
            advice_enabled: self.advice_enabled,
            automatic_limit_enabled: self.automatic_limit_enabled,
        }
        .serialize(serializer)
    }
}

impl UsageMonitorPreferences {
    /// The legacy projection flag represents the overall v2 choice, not one check.
    pub(crate) fn projection_enabled(&self) -> bool {
        self.policy
            .as_ref()
            .map_or(self.enabled, |policy| policy.monitor_enabled)
    }
    pub(crate) fn threshold_enabled(&self) -> bool {
        self.policy.as_ref().map_or(self.enabled, |policy| {
            policy.effective_preflight().threshold_enabled
        })
    }

    pub(crate) fn wrap_up_reminder(&self) -> WrapUpReminder {
        self.wrap_up_reminder.clone().unwrap_or_default()
    }

    pub(crate) fn advice_on(&self) -> bool {
        self.advice_enabled.unwrap_or(true)
    }

    pub(crate) fn automatic_limit_on(&self) -> bool {
        self.automatic_limit_enabled.unwrap_or(true)
    }

    /// Whether the saved thresholds limit automatic work: the monitor and a threshold check are on.
    pub(crate) fn thresholds_enabled(&self) -> bool {
        self.projection_enabled()
            && (self.threshold_enabled()
                || self
                    .policy
                    .as_ref()
                    .is_some_and(|policy| policy.effective_midway().threshold_enabled))
    }

    /// One host's saved threshold for a limit, raised by a project threshold. `None` when the
    /// thresholds are off or the user left this limit out.
    fn threshold(&self, host: &str, limit: Limit, project_raise: Option<u8>) -> Option<u8> {
        if !self.thresholds_enabled() {
            return None;
        }
        let tool = crate::usage_tools::parse_tool(host)?;
        crate::usage_tools::effective_limits(self, tool)
            .floor(limit)
            .map(|percent| percent.max(project_raise.unwrap_or(0)))
    }

    /// The 5-hour threshold at or below which no automatic work starts.
    pub(crate) fn five_hour_threshold(&self, host: &str, project_raise: Option<u8>) -> Option<u8> {
        self.threshold(host, Limit::FiveHour, project_raise)
    }

    /// One host's `auto` settings: defaults, then `usage_monitor.auto`, then the tool's own.
    pub(crate) fn auto_settings(&self, host: &str) -> AutoSettings {
        let global = DEFAULT_AUTO_SETTINGS.with(&self.auto.unwrap_or_default());
        self.tool_auto(host)
            .map_or(global, |layer| global.with(&layer))
    }

    /// One host's `auto` weekly floor with its origin, without the saved threshold.
    pub(crate) fn auto_weekly_floor(&self, host: &str) -> WeeklyFloor {
        let source = if self
            .tool_auto(host)
            .is_some_and(|layer| layer.weekly_floor_percent.is_some())
        {
            FloorSource::Tool
        } else if self
            .auto
            .is_some_and(|layer| layer.weekly_floor_percent.is_some())
        {
            FloorSource::User
        } else {
            FloorSource::Default
        };
        WeeklyFloor {
            percent: self.auto_settings(host).weekly_floor_percent,
            source,
        }
    }

    /// The weekly floor in force: the strictest of the `auto` floor, the saved weekly threshold
    /// and a project threshold. The product's default floor never raises a threshold the user
    /// set lower (OV170-298).
    pub(crate) fn weekly_floor(&self, host: &str, project_raise: Option<u8>) -> WeeklyFloor {
        let threshold = self
            .threshold(host, Limit::Weekly, None)
            .map(|percent| WeeklyFloor {
                percent,
                source: if self.tools.keys().any(|tool| tool.as_str() == host) {
                    FloorSource::Tool
                } else {
                    FloorSource::User
                },
            });
        let project = project_raise.map(|percent| WeeklyFloor {
            percent,
            source: FloorSource::Project,
        });
        let auto = self.auto_weekly_floor(host);
        let start = match threshold {
            Some(threshold) if auto.source == FloorSource::Default => threshold,
            _ => auto,
        };
        [threshold, project]
            .into_iter()
            .flatten()
            .fold(start, |strictest, floor| {
                if floor.percent > strictest.percent {
                    floor
                } else {
                    strictest
                }
            })
    }

    fn tool_auto(&self, host: &str) -> Option<AutoOverrides> {
        self.tools
            .iter()
            .find_map(|(tool, limits)| (tool.as_str() == host).then_some(limits.auto))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn predecessor_roundtrip_keeps_flat_policy_and_defaults() {
        let prefs: UsageMonitorPreferences = serde_json::from_value(json!({
            "enabled":false,"threshold_remaining_percent":5
        }))
        .unwrap();
        assert!(!prefs.threshold_enabled());
        assert_eq!(prefs.popup_enabled, None);
        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["enabled"], false);
        assert_eq!(saved["quota_reset_enabled"], true);
        assert!(saved.get("monitor_enabled").is_none());
    }

    #[test]
    fn v2_roundtrip_keeps_dormant_selections_without_flat_aliases() {
        let mut policy = UsageMonitorPolicy::from_legacy(true, true, true);
        policy.monitor_enabled = false;
        let mut value = serde_json::to_value(&policy).unwrap();
        value["threshold_remaining_percent"] = json!(5);
        let prefs: UsageMonitorPreferences = serde_json::from_value(value).unwrap();
        assert!(!prefs.threshold_enabled());
        assert_eq!(prefs.popup_enabled, Some(false));
        let saved = serde_json::to_value(&prefs).unwrap();
        assert!(saved.get("enabled").is_none());
        assert!(saved.get("quota_reset_enabled").is_none());
        assert_eq!(saved["preflight"]["threshold_enabled"], true);
        assert_eq!(saved["midway"]["enabled"], true);
        assert_eq!(saved["popup_enabled"], false);
        assert_eq!(
            serde_json::from_value::<UsageMonitorPreferences>(saved).unwrap(),
            prefs
        );
    }

    #[test]
    fn auto_settings_round_trip_and_the_strictest_weekly_floor_applies() {
        let prefs: UsageMonitorPreferences = serde_json::from_value(json!({
            "enabled": true, "threshold_remaining_percent": 10,
            "auto": {"pace_margin": 0.15, "weekly_floor_percent": 7},
            "tools": {"codex": {"five_hour_remaining_percent": 20,
                "weekly_remaining_percent": 25, "auto": {"weekly_floor_percent": 30}},
                "claude": {"five_hour_remaining_percent": 15,
                "weekly_remaining_percent": 20, "auto": {"weekly_floor_percent": 0}}}
        }))
        .unwrap();
        let floor = |percent, source| WeeklyFloor { percent, source };
        assert_eq!(prefs.auto_settings("claude").pace_margin.get(), 15);
        assert_eq!(prefs.auto_settings("claude").weekly_floor_percent, 0);
        assert_eq!(
            prefs.weekly_floor("codex", None),
            floor(30, FloorSource::Tool)
        );
        // The saved weekly threshold is stricter than this tool's `auto` floor of 0.
        assert_eq!(
            prefs.weekly_floor("claude", None),
            floor(20, FloorSource::Tool)
        );
        assert_eq!(
            prefs.auto_weekly_floor("claude"),
            floor(0, FloorSource::Tool)
        );
        assert_eq!(
            prefs.weekly_floor("antigravity", None),
            floor(10, FloorSource::User)
        );
        assert_eq!(prefs.five_hour_threshold("claude", None), Some(15));
        // OV170-165 test 36: a project threshold of 40 raises both.
        assert_eq!(
            prefs.weekly_floor("claude", Some(40)),
            floor(40, FloorSource::Project)
        );
        assert_eq!(prefs.five_hour_threshold("claude", Some(40)), Some(40));
        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["auto"]["pace_margin"], 0.15);
        assert_eq!(
            serde_json::from_value::<UsageMonitorPreferences>(saved).unwrap(),
            prefs
        );
        // With the monitor off only the `auto` floor is left.
        let mut off = prefs;
        off.enabled = false;
        assert_eq!(
            off.weekly_floor("antigravity", None),
            floor(7, FloorSource::User)
        );
        assert_eq!(off.five_hour_threshold("claude", None), None);
    }

    /// Reviewing the `usage-auto-settings` question keeps its `{}` default; an empty layer,
    /// global or per tool, is never written, so the settings file stays as it was.
    #[test]
    fn an_empty_auto_layer_is_never_written() {
        let prefs: UsageMonitorPreferences = serde_json::from_value(json!({
            "enabled": true, "threshold_remaining_percent": 20, "auto": {},
            "tools": {"codex": {"five_hour_remaining_percent": 20,
                "weekly_remaining_percent": 20, "auto": {}}}
        }))
        .unwrap();
        let saved = serde_json::to_value(&prefs).unwrap();
        assert!(saved.get("auto").is_none(), "{saved}");
        assert!(saved["tools"]["codex"].get("auto").is_none(), "{saved}");
        assert_eq!(prefs.auto, None);
        assert_eq!(prefs.tools[&SelectedHost::Codex].auto, None);
    }

    #[test]
    fn wrap_up_reminder_choices_round_trip_and_an_absent_one_is_never_written() {
        let prefs: UsageMonitorPreferences =
            serde_json::from_value(json!({"threshold_remaining_percent": 20})).unwrap();
        assert_eq!(prefs.wrap_up_reminder(), WrapUpReminder::default());
        let saved = serde_json::to_value(&prefs).unwrap();
        assert!(saved.get("wrap_up_reminder").is_none(), "{saved}");
        // One changed key keeps the other defaults.
        let prefs: UsageMonitorPreferences = serde_json::from_value(json!({
            "threshold_remaining_percent": 20,
            "wrap_up_reminder": {"slow_down_remaining_percent": 30}
        }))
        .unwrap();
        let reminder = prefs.wrap_up_reminder();
        assert_eq!(reminder.slow_down_remaining_percent, 30);
        assert_eq!(reminder.wrap_up_remaining_percent, 3);
        assert!(reminder.early_enabled && reminder.paid_enabled);
        assert_eq!(reminder.apps, [SelectedHost::Claude]);
        for refused in [
            json!({"wrap_up_remaining_percent": 0}),
            json!({"slow_down_remaining_percent": 100}),
            json!({"apps": ["other"]}),
            json!({"unknown": true}),
        ] {
            assert!(
                serde_json::from_value::<UsageMonitorPreferences>(json!({
                    "threshold_remaining_percent": 20, "wrap_up_reminder": refused
                }))
                .is_err(),
                "{refused}"
            );
        }
    }

    /// OV170-165 test 11: a stored value out of range, not a number or an unknown key is an
    /// error when read, never replaced by a default.
    #[test]
    fn invalid_stored_auto_settings_are_refused() {
        for auto in [
            json!({"pace_margin": 0.6}),
            json!({"large_task_floor": "high"}),
            json!({"reset_soon_minutes": 500}),
            json!({"weekly_floor": 5}),
        ] {
            assert!(
                serde_json::from_value::<UsageMonitorPreferences>(json!({
                    "threshold_remaining_percent": 20, "auto": auto
                }))
                .is_err(),
                "{auto}"
            );
        }
    }

    #[test]
    fn mixed_or_partial_policies_are_not_interpreted_as_legacy() {
        let mut value = serde_json::to_value(UsageMonitorPolicy::default()).unwrap();
        value["threshold_remaining_percent"] = json!(20);
        value["enabled"] = json!(false);
        assert!(serde_json::from_value::<UsageMonitorPreferences>(value.clone()).is_err());
        value.as_object_mut().unwrap().remove("enabled");
        value.as_object_mut().unwrap().remove("midway");
        assert!(serde_json::from_value::<UsageMonitorPreferences>(value).is_err());
    }
}
