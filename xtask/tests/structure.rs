use std::collections::{BTreeMap, BTreeSet};

use xtask::structure::{Crate, CrateRule, Rules, Source, judge, reused_paths};

fn rules() -> Rules {
    let rule = |lines, may_use: &[&str]| CrateRule {
        lines,
        may_use: may_use.iter().map(|s| (*s).to_owned()).collect(),
    };
    Rules {
        total_lines: 12,
        file_warn: 5,
        file_block: 10,
        old_commit: String::new(),
        shared_paths: BTreeSet::from(["README.md".to_owned()]),
        crates: BTreeMap::from([
            ("low".to_owned(), rule(8, &[])),
            ("high".to_owned(), rule(20, &["low"])),
        ]),
    }
}

fn krate(name: &str, uses: &[&str], text: &str) -> Crate {
    Crate {
        name: name.to_owned(),
        product: true,
        uses: uses.iter().map(|s| (*s).to_owned()).collect(),
        files: vec![Source { path: format!("{name}.rs"), text: text.to_owned() }],
    }
}

fn errors(crates: &[Crate]) -> Vec<String> {
    judge(&rules(), crates, "2027-01-15").errors
}

#[test]
fn code_within_the_limits_passes() {
    assert!(errors(&[krate("low", &[], "a\nb"), krate("high", &["low"], "a")]).is_empty());
}

#[test]
fn budgets_and_file_size_block() {
    assert_eq!(errors(&[krate("low", &[], &"x\n".repeat(9))]), ["low: 9 lines, budget 8"]);
    assert_eq!(errors(&[krate("high", &[], &"x\n".repeat(11))]), ["high.rs: 11 lines, limit 10"]);
    let both = [krate("low", &[], &"x\n".repeat(8)), krate("high", &[], &"x\n".repeat(5))];
    assert_eq!(errors(&both), ["total: 13 lines, budget 12"]);
}

#[test]
fn a_long_file_warns_before_it_blocks() {
    let report = judge(&rules(), &[krate("low", &[], &"x\n".repeat(6))], "2027-01-15");
    assert!(report.errors.is_empty());
    assert_eq!(report.warnings, ["low.rs: 6 lines"]);
}

#[test]
fn dependencies_point_one_way_and_every_crate_is_listed() {
    assert_eq!(errors(&[krate("low", &["high"], "")]), ["low may not depend on high"]);
    assert_eq!(errors(&[krate("other", &[], "")]), ["other: not listed in structure.toml"]);
}

#[test]
fn allow_needs_an_expiry_that_has_not_passed() {
    let allow =
        |reason: &str| krate("low", &[], &format!("#[allow(dead_code, reason = \"{reason}\")]"));
    assert_eq!(errors(&[allow("later")]).len(), 1);
    assert_eq!(errors(&[allow("EXPIRES(soon)")]).len(), 1);
    assert_eq!(errors(&[allow("EXPIRES(2027-01-14)")]), ["low.rs:1: expired on 2027-01-14"]);
    assert!(errors(&[allow("EXPIRES(2027-01-15)")]).is_empty());
    let split = "#[allow(\n    dead_code,\n    reason = \"EXPIRES(2027-01-14)\"\n)]";
    assert_eq!(errors(&[krate("low", &[], split)]), ["low.rs:1: expired on 2027-01-14"]);
    let shim = "// Old format. EXPIRES(2027-01-14)";
    assert_eq!(errors(&[krate("low", &[], shim)]), ["low.rs:1: expired on 2027-01-14"]);
}

#[test]
fn an_old_path_is_rejected_unless_shared() {
    let found = reused_paths(&rules(), "README.md\nold.rs\nnew.rs\n", "README.md\nold.rs\n");
    assert_eq!(found, ["old.rs: this path belongs to the old code"]);
}
