use super::*;

const KO: InterfaceLanguage = InterfaceLanguage::Ko;
const EN: InterfaceLanguage = InterfaceLanguage::En;
const TODAY: &str = "2026-12-24";
const FREE_ORG: &str = r#"[{"id":"org-1","name":"mine","plan":"free"}]"#;

fn neon(plan: &str) -> PlanJudgement {
    judge_neon_organization(&format!(r#"[{{"id":"org-1","plan":"{plan}"}}]"#), "org-1")
}

fn cluster(tier: &str) -> String {
    format!(
        r#"{{"name":"hive-knowledge","replicationSpecs":[{{"regionConfigs":[{{"electableSpecs":{{"instanceSize":"{tier}"}}}}]}}]}}"#
    )
}

fn supabase(page: SupabasePage) -> PlanJudgement {
    judge_supabase_organization(page, "org-1")
}

/// Every judgement that is paid or unknown, for all three services.
fn not_free() -> Vec<PlanJudgement> {
    vec![
        neon("launch"),
        neon("scale"),
        neon("some-new-plan"),
        neon("Free"),
        neon("free_trial"),
        judge_neon_organization("not json", "org-1"),
        judge_neon_organization("[]", "org-1"),
        judge_neon_organization(FREE_ORG, "org-2"),
        judge_neon_organization(r#"[{"id":"org-1"}]"#, "org-1"),
        judge_atlas_cluster(&cluster("FLEX"), "p1"),
        judge_atlas_cluster(&cluster("M10"), "p1"),
        judge_atlas_cluster("{}", "p1"),
        judge_atlas_project("", "p1"),
        judge_atlas_project("{}", "p1"),
        judge_atlas_project(r#"{"results":[],"totalCount":1}"#, "p1"),
        judge_atlas_project(
            &format!(r#"{{"results":[{}],"totalCount":2}}"#, cluster("M0")),
            "p1",
        ),
        judge_atlas_project(
            &format!(r#"{{"results":[{},{}]}}"#, cluster("M0"), cluster("FLEX")),
            "p1",
        ),
        supabase(SupabasePage::ProPlan { spend_cap_on: true }),
        supabase(SupabasePage::ProPlan {
            spend_cap_on: false,
        }),
        supabase(SupabasePage::TeamOrEnterprise),
        supabase(SupabasePage::NotSeen),
    ]
}

/// Every judgement that is free.
fn free() -> Vec<PlanJudgement> {
    vec![
        neon("free"),
        judge_neon_organization(&format!(r#"{{"organizations":{FREE_ORG}}}"#), "org-1"),
        judge_atlas_project(r#"{"results":[],"totalCount":0}"#, "p1"),
        judge_atlas_project(r#"{"totalCount":0}"#, "p1"),
        judge_atlas_cluster(&cluster("M0"), "p1"),
        supabase(SupabasePage::FreePlan),
    ]
}

#[test]
fn sb22_no_creation_on_a_plan_that_is_not_free_even_with_consent() {
    for judgement in not_free() {
        for confirmed in [true, false] {
            assert_eq!(
                creation_command(&judgement, "ap-southeast-1", confirmed),
                Err(CommandRefusal::NotFree(judgement.verdict())),
                "{judgement:?}"
            );
        }
        assert_ne!(judgement.verdict(), PlanVerdict::Free);
    }
}

#[test]
fn sb22_a_free_plan_still_needs_consent_and_fixes_the_free_tier() {
    for judgement in free() {
        assert_eq!(
            creation_command(&judgement, "ap-southeast-1", false),
            Err(CommandRefusal::NotConfirmed)
        );
        let command = creation_command(&judgement, "ap-southeast-1", true).expect("free plan");
        let line = command.arguments().join(" ");
        assert!(line.contains(PROJECT_NAME), "{line}");
        assert!(line.contains(&judgement.scope), "{line}");
        assert!(!line.contains('<'), "{line}");
        for costly in ["size", "cu", "backup", "high-availability", "disk"] {
            assert!(!line.contains(&format!("--{costly}")), "{line}");
        }
        assert_eq!(
            line.contains("--tier M0"),
            command.program() == "atlas",
            "{line}"
        );
    }
}

#[test]
fn sb23_an_unchecked_organization_creates_nothing() {
    let twice = r#"[{"id":"org-1","plan":"free"},{"id":"org-1","plan":"launch"}]"#;
    let unchecked = [
        judge_neon_organization("", "org-1"),
        judge_neon_organization(FREE_ORG, "other"),
        judge_neon_organization(r#"[{"id":"org-1","plan":null}]"#, "org-1"),
        judge_neon_organization(twice, "org-1"),
        judge_atlas_project(r#"{"error":"login"}"#, "p1"),
        judge_atlas_cluster(r#"{"name":"hive-knowledge"}"#, "p1"),
        supabase(SupabasePage::NotSeen),
    ];
    for judgement in unchecked {
        assert_eq!(judgement.verdict(), PlanVerdict::Unknown, "{judgement:?}");
        assert_eq!(
            creation_command(&judgement, "ap-southeast-1", true),
            Err(CommandRefusal::NotFree(PlanVerdict::Unknown))
        );
        assert_eq!(
            sync_decision(&judgement, None, TODAY),
            SyncDecision::Stopped(SyncStop::PlanNotChecked)
        );
    }
}

#[test]
fn sb24_thresholds_are_exact() {
    use CapacityLevel::{Normal, NotMeasured, Notice, UploadsStopped};
    for (judgement, limit) in [
        (neon("free"), 1_000_000_000_u64),
        (judge_atlas_cluster(&cluster("M0"), "p1"), 500_000_000),
        (supabase(SupabasePage::FreePlan), 500_000_000),
        (
            supabase(SupabasePage::ProPlan { spend_cap_on: true }),
            8_000_000_000,
        ),
        // An expired login keeps the free limit.
        (supabase(SupabasePage::NotSeen), 500_000_000),
    ] {
        for (used, level, uploads) in [
            (0, Normal, true),
            (limit / 100 * 80 - 1, Normal, true),
            (limit / 100 * 80, Notice, true),
            (limit / 100 * 95 - 1, Notice, true),
            (limit / 100 * 95, UploadsStopped, false),
            (limit, UploadsStopped, false),
            (u64::MAX, UploadsStopped, false),
        ] {
            let measured = capacity(&judgement, Some(used));
            assert_eq!(measured.level(), level, "{used} of {limit}");
            assert_eq!(measured.uploads_allowed(), uploads, "{used} of {limit}");
        }
        let missing = capacity(&judgement, None);
        assert_eq!(missing.level(), NotMeasured);
        assert!(!missing.uploads_allowed());
    }
    assert_eq!(capacity(&neon("launch"), Some(1)).level(), NotMeasured);
}

#[test]
fn sb25_only_listed_commands_pass() {
    use CloudProvider::{Mongodb, Neon, Supabase};
    let command = read_command(Neon, &["orgs", "list", "--output", "json"]).expect("listed");
    assert_eq!(command.program(), "neon");
    let list = ["clusters", "list", "--projectId", "p1", "--output", "json"];
    assert!(read_command(Mongodb, &list).is_ok());

    let refused: &[(CloudProvider, &[&str])] = &[
        (Neon, &[]),
        (Neon, &["orgs", "list"]),
        (Neon, &["orgs", "list", "--output", "json", "--help"]),
        (Neon, &["projects", "create", "--name", PROJECT_NAME]),
        (Neon, &["projects", "delete", "p1"]),
        (
            Neon,
            &["projects", "list", "--org-id", "--help", "--output", "json"],
        ),
        (
            Neon,
            &["projects", "list", "--org-id", "a b", "--output", "json"],
        ),
        (
            Neon,
            &["projects", "list", "--org-id", "", "--output", "json"],
        ),
        (Mongodb, &["orgs", "list", "--output", "json"]),
        (
            Mongodb,
            &["projects", "create", PROJECT_NAME, "--orgId", "o1"],
        ),
        (
            Mongodb,
            &["clusters", "create", PROJECT_NAME, "--tier", "M10"],
        ),
        (Supabase, &["projects", "create", PROJECT_NAME, "--yes"]),
    ];
    for (provider, arguments) in refused {
        assert_eq!(
            read_command(*provider, arguments),
            Err(CommandRefusal::NotListed),
            "{arguments:?}"
        );
    }
    // No creating command is reachable as a reading one.
    for provider in [Neon, Mongodb, Supabase] {
        assert!(read_command(provider, creation_arguments(provider)).is_err());
    }
    assert!(read_command(Mongodb, ATLAS_PROJECT_ARGUMENTS).is_err());
}

#[test]
fn sb25_an_empty_atlas_project_needs_consent_and_has_fixed_arguments() {
    assert_eq!(
        atlas_project_command("o1", false),
        Err(CommandRefusal::NotConfirmed)
    );
    for org_id in ["", "--projectOwnerId", "o 1", "o1;x"] {
        assert_eq!(
            atlas_project_command(org_id, true),
            Err(CommandRefusal::InvalidValue),
            "{org_id}"
        );
    }
    let command = atlas_project_command("o1", true).expect("confirmed");
    assert_eq!(command.program(), "atlas");
    assert_eq!(
        command.arguments().join(" "),
        "projects create hive-knowledge --orgId o1 --output json"
    );
}

#[test]
fn sb33_removing_a_computer_needs_consent_and_names_one_user() {
    let user = "hive_sync_abcd1234";
    assert_eq!(
        atlas_user_removal_command("p1", user, false),
        Err(CommandRefusal::NotConfirmed)
    );
    for (project, name) in [
        ("p1", "--force"),
        ("--help", user),
        ("p1", "a b"),
        ("", user),
    ] {
        assert_eq!(
            atlas_user_removal_command(project, name, true),
            Err(CommandRefusal::InvalidValue),
            "{project} {name}"
        );
    }
    let command = atlas_user_removal_command("p1", user, true).expect("confirmed");
    assert_eq!(command.program(), "atlas");
    assert_eq!(
        command.arguments().join(" "),
        "dbusers delete hive_sync_abcd1234 --projectId p1 --force"
    );
    let arguments: Vec<_> = command.arguments().iter().map(String::as_str).collect();
    assert!(read_command(CloudProvider::Mongodb, &arguments).is_err());
}

#[test]
fn sb25_values_cannot_smuggle_an_option() {
    for region in ["", "--tier=M10", "us east", "a;b", &"x".repeat(65)] {
        assert_eq!(
            creation_command(&neon("free"), region, true),
            Err(CommandRefusal::InvalidValue),
            "{region}"
        );
    }
    let odd = judge_neon_organization(r#"[{"id":"--help","plan":"free"}]"#, "--help");
    assert_eq!(
        creation_command(&odd, "aws-ap-southeast-1", true),
        Err(CommandRefusal::InvalidValue)
    );
}

#[test]
fn sb26_the_creation_notice_is_complete_in_both_languages() {
    for judgement in not_free() {
        let service = info(judgement.provider);
        for language in [KO, EN] {
            let text = creation_notice(&judgement, "ap-southeast-1", language, TODAY)
                .expect("a refused plan has a notice");
            for part in [
                service.name.as_str(),
                service.billing_url.as_str(),
                service.pricing_url.as_str(),
                PROJECT_NAME,
                "ap-southeast-1",
                "$",
                TODAY,
            ] {
                assert!(text.contains(part), "missing {part}: {text}");
            }
            assert!(text.contains(free_way(judgement.provider, language)));
            assert_eq!(has_hangul(&text), language == KO, "{text}");
        }
    }
    for judgement in free() {
        assert_eq!(creation_notice(&judgement, "r", KO, TODAY), None);
    }
}

#[test]
fn sb26_sync_and_capacity_notices_follow_the_language() {
    let stops = [
        (neon("launch"), None),
        (supabase(SupabasePage::TeamOrEnterprise), None),
        (
            supabase(SupabasePage::ProPlan {
                spend_cap_on: false,
            }),
            Some(TODAY),
        ),
        (supabase(SupabasePage::NotSeen), None),
        (supabase(SupabasePage::NotSeen), Some("2026-01-01")),
        (supabase(SupabasePage::NotSeen), Some("2026-12-01")),
    ];
    for (judgement, last) in stops {
        let decision = sync_decision(&judgement, last, TODAY);
        for language in [KO, EN] {
            let text = sync_notice(&judgement, &decision, language).expect("something to say");
            assert_eq!(has_hangul(&text), language == KO, "{text}");
        }
    }
    let free = neon("free");
    assert_eq!(sync_notice(&free, &SyncDecision::Allowed, KO), None);
    for used in [Some(800_000_000), Some(950_000_000), None] {
        for language in [KO, EN] {
            let text = capacity_notice(&free, &capacity(&free, used), language).expect("a notice");
            assert_eq!(has_hangul(&text), language == KO, "{text}");
        }
    }
    let normal = capacity(&free, Some(1));
    assert_eq!(capacity_notice(&free, &normal, KO), None);
}

#[test]
fn sb27_old_prices_ask_for_another_look() {
    let checked = days_from_civil(&table().checked_on).expect("a date");
    let on = |days: i64| hive_core::workspace::civil_date(checked + days);
    for (today, old) in [
        (on(0), false),
        (on(90), false),
        (on(91), true),
        (on(-1), true),
        ("unreadable".to_owned(), true),
    ] {
        let ko = creation_notice(&neon("launch"), "r", KO, &today).expect("notice");
        let en = creation_notice(&neon("launch"), "r", EN, &today).expect("notice");
        assert_eq!(ko.contains("공식 화면에서 다시 확인"), old, "{today}: {ko}");
        assert_eq!(en.contains("check the official page again"), old, "{en}");
    }
}

#[test]
fn sync_needs_a_free_plan_or_a_confirmed_spend_cap() {
    for judgement in free() {
        assert_eq!(
            sync_decision(&judgement, None, TODAY),
            SyncDecision::Allowed
        );
    }
    let capped = supabase(SupabasePage::ProPlan { spend_cap_on: true });
    assert_eq!(sync_decision(&capped, None, TODAY), SyncDecision::Allowed);
    // A paid answer always wins over an earlier free check.
    for paid in [
        neon("launch"),
        neon("some-new-plan"),
        judge_atlas_cluster(&cluster("FLEX"), "p1"),
        supabase(SupabasePage::TeamOrEnterprise),
    ] {
        assert_eq!(
            sync_decision(&paid, Some(TODAY), TODAY),
            SyncDecision::Stopped(SyncStop::PlanNotSupported)
        );
    }
}

#[test]
fn an_earlier_check_counts_for_ninety_days() {
    let unknown = judge_neon_organization("", "org-1");
    let today = days_from_civil(TODAY).expect("a date");
    for (age, allowed) in [(0, true), (90, true), (91, false), (-1, false)] {
        let day = hive_core::workspace::civil_date(today - age);
        let decision = sync_decision(&unknown, Some(&day), TODAY);
        let expected = if allowed {
            SyncDecision::AllowedByEarlierCheck { checked_on: day }
        } else {
            SyncDecision::Stopped(SyncStop::CheckTooOld)
        };
        assert_eq!(decision, expected, "{age} days");
    }
}

#[test]
fn the_plan_table_is_usable() {
    for provider in [
        CloudProvider::Neon,
        CloudProvider::Mongodb,
        CloudProvider::Supabase,
    ] {
        let service = info(provider);
        let free = service.plan.iter().filter(|p| p.sync == SyncRule::Free);
        assert_eq!(free.count(), 1, "{}", service.name);
        for plan in &service.plan {
            assert_eq!(plan.sync == SyncRule::Never, plan.db_bytes.is_none());
        }
        for url in [&service.pricing_url, &service.billing_url] {
            assert!(url.starts_with("https://"), "{url}");
        }
    }
}

#[test]
fn a_reported_plan_name_cannot_inject_text() {
    let odd = neon("x\\u001b[31m\\nrun this: https://evil.example");
    let text = creation_notice(&odd, "r", EN, TODAY).expect("notice");
    assert!(
        !text.contains('\u{1b}') && !text.contains("https://evil"),
        "{text}"
    );
}

fn has_hangul(text: &str) -> bool {
    text.chars().any(|c| ('가'..='힣').contains(&c))
}
