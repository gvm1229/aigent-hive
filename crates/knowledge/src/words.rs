//! How text becomes words that can be compared, in Korean and English. No model, no dictionary.

/// Endings of Korean words, longest first. Cutting one leaves the part that carries the meaning.
const ENDINGS: [&str; 46] = [
    "에서는",
    "으로는",
    "이라고",
    "하는지",
    "인가요",
    "할까요",
    "합니다",
    "했는지",
    "에게서",
    "에서",
    "에게",
    "으로",
    "까지",
    "부터",
    "처럼",
    "보다",
    "라고",
    "이나",
    "에는",
    "에도",
    "들을",
    "들은",
    "들이",
    "하는",
    "하기",
    "해서",
    "하면",
    "하고",
    "했던",
    "한다",
    "해줘",
    "할지",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "에",
    "도",
    "로",
    "와",
    "과",
    "만",
    "한",
];

/// Words that say how something is asked and not what about.
const COMMON: [&str; 84] = [
    "the",
    "and",
    "for",
    "with",
    "that",
    "this",
    "from",
    "have",
    "has",
    "are",
    "was",
    "were",
    "can",
    "you",
    "your",
    "what",
    "when",
    "how",
    "why",
    "which",
    "who",
    "please",
    "should",
    "would",
    "could",
    "will",
    "into",
    "about",
    "them",
    "then",
    "than",
    "there",
    "here",
    "not",
    "but",
    "all",
    "any",
    "make",
    "need",
    "want",
    "use",
    "using",
    "also",
    "just",
    "now",
    "like",
    "let",
    "get",
    "add",
    "do",
    "does",
    "is",
    "it",
    "in",
    "on",
    "of",
    "to",
    "an",
    "at",
    "be",
    "or",
    "if",
    "we",
    "my",
    "me",
    "so",
    "이거",
    "그거",
    "저거",
    "이것",
    "그것",
    "무엇",
    "무슨",
    "어떤",
    "어떻게",
    "지금",
    "다시",
    "그럼",
    "그리고",
    "해주",
    "주세요",
    "있는",
    "없는",
    "대해",
];

/// The distinct words of `text`, in the order they come.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for word in all_words(text) {
        if !found.contains(&word) {
            found.push(word);
        }
    }
    found
}

/// Every word of `text` that says something.
pub(crate) fn all_words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut kind = Kind::Other;
    for c in text.chars().chain([' ']) {
        let next = Kind::of(c);
        if next != kind {
            keep(&word, kind, &mut found);
            word.clear();
            kind = next;
        }
        word.extend(c.to_lowercase());
    }
    found
}

/// Whether two words mean the same as far as their spelling shows.
pub(crate) fn same(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short == long {
        return true;
    }
    let korean = Kind::of(short.chars().next().unwrap_or(' ')) == Kind::Korean;
    // Korean joins words, so the beginning is enough. English only changes the ending.
    let (least, longer) = if korean { (2, 4) } else { (4, 3) };
    let length = short.chars().count();
    long.starts_with(short) && length >= least && long.chars().count() - length <= longer
}

/// The beginning that every word `same` as this one has.
pub(crate) fn shortest(word: &str) -> String {
    let length = word.chars().count();
    let korean = Kind::of(word.chars().next().unwrap_or(' ')) == Kind::Korean;
    let least =
        if korean { 2.max(length.saturating_sub(4)) } else { 4.max(length.saturating_sub(3)) };
    word.chars().take(least).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Korean,
    Latin,
    Other,
}

impl Kind {
    fn of(c: char) -> Self {
        match c {
            '가'..='힣' => Self::Korean,
            c if c.is_alphanumeric() => Self::Latin,
            _ => Self::Other,
        }
    }
}

fn keep(word: &str, kind: Kind, found: &mut Vec<String>) {
    let word = match kind {
        Kind::Other => return,
        Kind::Latin => word,
        Kind::Korean => stem(word),
    };
    if word.chars().count() >= 2 && !COMMON.contains(&word) {
        found.push(word.to_owned());
    }
}

fn stem(word: &str) -> &str {
    let cut = ENDINGS
        .iter()
        .find_map(|ending| word.strip_suffix(ending).filter(|rest| rest.chars().count() >= 2));
    cut.unwrap_or(word)
}
