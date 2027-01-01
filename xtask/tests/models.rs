use xtask::models::choose_from;

const PAGE: &str = "| `claude-opus-5-6` | `claude-opus-4-8-20260101` | claude-opus-5-5 |\n\
                    gpt-6.1-sol, gpt-6.2-sol and gpt-6.2-sol-cyber\n gemini-4-neon";

fn families(more: &str) -> String {
    let one = |host: &str, id: &str| {
        format!(
            "[[family]]\nhost = \"{host}\"\nkind = \"hard\"\npage = \"p\"\nid = \"{id}\"\ndash = {}\n",
            host == "claude"
        )
    };
    let all = [one("claude", "claude-opus-{}"), one("antigravity", "gemini-{}-neon")];
    format!("[pages]\np = \"x\"\n{}{}{more}", all.concat(), one("codex", "gpt-{}-sol"))
}

#[test]
fn the_newest_version_of_each_family_is_chosen() {
    let (table, missing) = choose_from(&families(""), PAGE, "{}").unwrap();
    for id in ["claude-opus-5-6", "gpt-6.2-sol", "gemini-4-neon"] {
        assert!(table.contains(&format!("\"{id}\"")), "{id}: {table}");
    }
    assert!(missing.is_empty());
}

#[test]
fn a_held_family_waits_for_the_version_after_the_skipped_one() {
    let held = families("stay = \"6.1\"\nskip = [\"6.2\"]\n");
    assert!(choose_from(&held, PAGE, "{}").unwrap().0.contains("gpt-6.1-sol"));
    let patched = format!("{PAGE} gpt-6.2.1-sol");
    assert!(choose_from(&held, &patched, "{}").unwrap().0.contains("gpt-6.1-sol"));
    let later = format!("{PAGE} gpt-6.3-sol");
    assert!(choose_from(&held, &later, "{}").unwrap().0.contains("gpt-6.3-sol"));
}

#[test]
fn a_family_that_is_gone_keeps_its_model_and_is_named() {
    let old = r#"{"codex": {"hard": "gpt-6-sol"}}"#;
    let (table, missing) = choose_from(&families(""), "nothing", old).unwrap();
    assert!(table.contains("gpt-6-sol"));
    assert_eq!(missing.len(), 3);
}
