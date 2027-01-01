/// Text that must not be saved like any other.
#[derive(Debug, PartialEq, Eq)]
pub enum Sensitive {
    /// A password or key. Hive never stores one.
    Secret(&'static str),
    /// Something about a person. It belongs in the confidential place.
    Personal(&'static str),
}

/// How keys of well-known services start.
const KEYS: [&str; 12] = [
    "sk-",
    "sk_live_",
    "ghp_",
    "gho_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
    "npm_",
    "eyJ",
];

/// Looks for a secret first, then for personal data. It finds common shapes, not everything.
pub fn sensitive(text: &str) -> Option<Sensitive> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(Sensitive::Secret("a private key"));
    }
    let words = || text.split(|c: char| c.is_whitespace() || "\"'`,;()<>[]{}=".contains(c));
    if words().any(|word| KEYS.iter().any(|key| word.starts_with(key) && word.len() >= 20)) {
        return Some(Sensitive::Secret("an access key"));
    }
    if words().any(is_email) {
        return Some(Sensitive::Personal("an email address"));
    }
    digits(text)
}

fn is_email(word: &str) -> bool {
    let Some((name, host)) = word.trim_matches(['.', ':']).split_once('@') else { return false };
    let host_ok = host.split('.').count() > 1
        && host.split('.').all(|part| !part.is_empty())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    let ending = host.rsplit('.').next().unwrap_or("");
    let public = ["noreply", "no-reply", "git"].contains(&name) || host.ends_with("example.com");
    !name.is_empty() && host_ok && ending.chars().all(|c| c.is_ascii_alphabetic()) && !public
}

/// Phone, resident registration and card numbers, by the lengths of their groups.
fn digits(text: &str) -> Option<Sensitive> {
    let mut run = String::new();
    for c in text.chars().chain(['\n']) {
        if c.is_ascii_digit() || (!run.is_empty() && (c == '-' || c == ' ')) {
            run.push(c);
            continue;
        }
        let groups: Vec<&str> = run.split(['-', ' ']).filter(|g| !g.is_empty()).collect();
        let lengths: Vec<usize> = groups.iter().map(|g| g.len()).collect();
        let first = groups.first().copied().unwrap_or("");
        let found = match lengths[..] {
            [6, 7] => Some("a resident registration number"),
            [4, 4, 4, 4] => Some("a card number"),
            [2 | 3, 3 | 4, 4] if first.starts_with('0') => Some("a phone number"),
            [2, 2, 3 | 4, 4] if first == "82" => Some("a phone number"),
            [3, 3, 4] => Some("a phone number"),
            [11] if first.starts_with("01") => Some("a phone number"),
            _ => None,
        };
        if let Some(found) = found {
            return Some(Sensitive::Personal(found));
        }
        run.clear();
    }
    None
}
