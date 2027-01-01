/// Text that must not be saved like any other.
#[derive(Debug, PartialEq, Eq)]
pub enum Sensitive {
    /// A password or key. Hive never stores one.
    Secret(&'static str),
    /// Something about a person. It belongs in the confidential place.
    Personal(&'static str),
}

/// How keys of well-known services start, and how many letters and digits follow at least.
const KEYS: [(&str, usize); 21] = [
    ("eyJ", 9),
    ("sk-ant-", 20),
    ("sk-proj-", 20),
    ("sk-", 32),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghs_", 20),
    ("ghu_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("xoxa-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("xoxs-", 16),
    ("AKIA", 16),
    ("AIza", 30),
    ("npm_", 30),
];

/// Looks for a secret first, then for personal data.
///
/// It finds common shapes and not everything. A password in a plain sentence looks like any
/// other word.
pub fn sensitive(text: &str) -> Option<Sensitive> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(Sensitive::Secret("a private key"));
    }
    if KEYS.iter().any(|(start, least)| has_key(text, start, *least)) {
        return Some(Sensitive::Secret("an access key"));
    }
    if text.split("://").skip(1).any(signs_in) {
        return Some(Sensitive::Secret("an address with a password in it"));
    }
    if text.match_indices('@').any(|(at, _)| is_email(&text[..at], &text[at + 1..])) {
        return Some(Sensitive::Personal("an email address"));
    }
    digits(text).map(Sensitive::Personal)
}

/// A key stands alone: nothing before its start belongs to the same word.
fn has_key(text: &str, start: &str, least: usize) -> bool {
    text.match_indices(start).any(|(at, _)| {
        let alone = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        let rest = text[at + start.len()..].chars();
        let rest: String =
            rest.take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect();
        // Words joined by dashes have no digits, and a key that starts like a word has.
        let word = start.ends_with('-') || start.ends_with('_');
        alone && rest.len() >= least && (!word || rest.contains(|c: char| c.is_ascii_digit()))
    })
}

/// `user:password@host`, as the part of an address after its protocol.
fn signs_in(rest: &str) -> bool {
    let end = rest.find(|c: char| c.is_whitespace() || "\"'`".contains(c));
    let Some((account, _)) = rest[..end.unwrap_or(rest.len())].rsplit_once('@') else {
        return false;
    };
    account.split_once(':').is_some_and(|(name, password)| {
        // `localhost:8080/a@b` has a port and a path there.
        let port = password.split('/').next().is_some_and(|p| p.parse::<u16>().is_ok());
        !name.contains('/') && !password.is_empty() && !(port && password.contains('/'))
    })
}

/// Whether an address stands around an `@`, whatever touches it: a question mark, a Korean
/// particle or a star of Markdown.
fn is_email(before: &str, after: &str) -> bool {
    let name_start = before.rfind(|c: char| !c.is_ascii_alphanumeric() && !"._%+-".contains(c));
    let rest = name_start.map_or(before, |at| &before[at..]);
    let name = rest.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let end = after.find(|c: char| !c.is_ascii_alphanumeric() && !".-".contains(c));
    let (host, next) = after.split_at(end.unwrap_or(after.len()));
    let host = host.trim_end_matches(['.', '-']);
    // A path after the host makes it the address of a repository or a page.
    let place = next.starts_with('/')
        || next.starts_with(':') && next[1..].starts_with(|c: char| !c.is_whitespace());
    let parts: Vec<&str> = host.split('.').collect();
    let ending = parts
        .last()
        .is_some_and(|last| last.len() > 1 && last.chars().all(|c| c.is_ascii_alphabetic()));
    let public = ["noreply", "no-reply", "git"].contains(&name) || host.ends_with("example.com");
    !name.is_empty() && !place && !public && ending && parts.len() > 1 && !parts.contains(&"")
}

/// Phone, resident registration and card numbers, by the lengths of their groups.
fn digits(text: &str) -> Option<&'static str> {
    // Groups of digits that stand next to each other, with what is between them.
    let mut runs: Vec<Vec<String>> = Vec::new();
    let mut open = false;
    let mut gap = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            if open && gap.is_empty() {
                runs.last_mut()?.last_mut()?.push(c);
            } else if open && [" ", "-", ".", ") ", ")", ")-"].contains(&gap.as_str()) {
                runs.last_mut()?.push(c.to_string());
            } else {
                // A digit right after a letter belongs to a name, such as `v2`.
                runs.push(vec![c.to_string()]);
            }
            open = true;
            gap.clear();
        } else {
            gap.push(c);
            open &= gap.len() <= 2;
        }
    }
    runs.iter().find_map(|groups| {
        (1..=4).find_map(|size| groups.windows(size).find_map(|window| shape(window)))
    })
}

fn shape(groups: &[String]) -> Option<&'static str> {
    let lengths: Vec<usize> = groups.iter().map(String::len).collect();
    let first = groups[0].as_str();
    let all = groups.concat();
    match lengths[..] {
        [6, 7] | [13] if is_resident(&all) => Some("a resident registration number"),
        [4, 4, 4, 4] | [16] if is_card(&all) => Some("a card number"),
        [2 | 3, 3 | 4, 4] if first.starts_with('0') => Some("a phone number"),
        [2, 2, 3 | 4, 4] if first == "82" => Some("a phone number"),
        [3, 3, 4] => Some("a phone number"),
        [11] if first.starts_with("01") => Some("a phone number"),
        _ => None,
    }
}

/// A birthday and then a digit for century and sex.
fn is_resident(digits: &str) -> bool {
    let number = |range: std::ops::Range<usize>| digits[range].parse::<u32>().unwrap_or(0);
    (1..=12).contains(&number(2..4)) && (1..=31).contains(&number(4..6)) && number(6..7) <= 8
}

/// The start and the check digit that every card number has.
fn is_card(digits: &str) -> bool {
    let start = digits[..2].parse::<u32>().unwrap_or(0);
    if !matches!(start, 22..=27 | 35 | 40..=69) {
        return false;
    }
    let sum: u32 = digits
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
        .map(|(index, digit)| match index % 2 {
            0 => digit,
            _ => digit * 2 / 10 + digit * 2 % 10,
        })
        .sum();
    sum.is_multiple_of(10)
}
