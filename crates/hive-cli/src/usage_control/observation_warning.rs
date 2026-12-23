//! A failed or missing measurement warns and never blocks (OV160-013 U1, ADR-0032).
use super::{
    capture_failure::CaptureFailure, missing_window_labels, ActionResult, EnforcementTrace,
    Evidence, InstalledUsageConfig, SessionBinding, TurnObservation,
};
use hive_core::sha256_digest;
use serde_json::json;

pub(super) fn result(
    config: &InstalledUsageConfig,
    binding: &SessionBinding,
    observation: &TurnObservation,
    trace: &EnforcementTrace,
) -> ActionResult {
    ActionResult {
        schema_version: 1,
        action: "CheckUsage",
        status: "success",
        exit_code: 0,
        code: "hive.usage-observation-warning",
        message: String::new(),
        changed_paths: Vec::new(),
        evidence: vec![Evidence {
            kind: "file",
            locator: config.config_locator.clone(),
            digest: sha256_digest(&config.bytes),
        }],
        next_action: None,
        data: Some(
            json!({"policy_schema_version":2,"policy_evaluated":true,"enforcement_enabled":true,
            "guard_enabled":config.policy.is_some() || config.guard_enabled,
            "enforced":false,"observation_required":true,"observation_available":false,"observation_failure":"warn",
            "attempted_at":observation.measured_at,"host_scope":binding.host_scope,"session_id_digest":binding.session_digest,
            "process_id":binding.process_id,"threshold_remaining_percent":config.threshold,"policy_digest":trace.policy_digest,
            "scope":"automatic-dispatch-preflight","authorizes_dispatch":false}),
        ),
    }
}

/// Name the missing windows, the cause and the fix in the warning result (OV160-013 U1/U3/U5).
pub(super) fn describe(
    result: &mut ActionResult,
    config: &InstalledUsageConfig,
    observation: &TurnObservation,
    failure: Option<&CaptureFailure>,
    shown: bool,
) {
    let korean = config.interface_language == "ko";
    let missing_windows = if observation.missing_windows.is_empty() {
        missing_window_labels(config, None)
    } else {
        observation.missing_windows.clone()
    };
    // A rejected status-line payload explains an absent or old Claude measurement.
    let cause = if failure.is_some()
        && matches!(
            observation.cause,
            "no-measurement" | "measurement-stale" | "window-missing" | "relay-required"
        ) {
        "capture-failed"
    } else {
        observation.cause
    };
    let windows = missing_windows
        .iter()
        .map(|window| crate::discord::window_display(window, korean))
        .collect::<Vec<_>>()
        .join(", ");
    let cause_text = crate::discord::observation_cause_display(
        cause,
        &config.primary_host,
        failure.map(|failure| failure.reason.as_str()),
        korean,
    );
    let fix = crate::discord::observation_fix_command(&config.primary_host);
    let message = if korean {
        format!("사용량 측정 없음({windows}): {cause_text}. 경고 후 작업 계속. 해결: `{fix}`")
    } else {
        format!(
            "Usage is not measured ({windows}): {cause_text}. Work continues with a warning. Fix: `{fix}`"
        )
    };
    result.message.clone_from(&message);
    result.next_action.clone_from(&observation.next_action);
    if let Some(data) = result.data.as_mut() {
        data["missing_windows"] = json!(missing_windows);
        data["observation_cause"] = json!(cause);
        // OV170-165 test 80: every measurement class carries the evidence that decided it.
        let (class, basis) = super::auto_mode::measurement_basis(cause, &config.primary_host);
        data["measurement_class"] = json!(class);
        data["basis"] = json!(basis);
        data["missing_measurement"] = json!(observation.missing_measurement);
        data["capture_failure"] = failure.map_or(serde_json::Value::Null, CaptureFailure::to_json);
        data["fix_command"] = json!(fix);
        data["notice"] = if shown {
            json!({"kind": "observation-unavailable", "message": message})
        } else {
            serde_json::Value::Null
        };
    }
}
