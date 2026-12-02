//! Names and display text for the ten functional entry points.
#[derive(Clone, Copy, Debug)]
pub struct SubFunction {
    pub name: &'static str,
    pub korean: &'static str,
    pub purpose_en: &'static str,
    pub purpose_ko: &'static str,
    /// The sub-function's role in one phrase; the Skill descriptions and sub-function notices share it.
    pub summary_en: &'static str,
    pub summary_ko: &'static str,
    pub role: &'static str,
    pub display_name: &'static str,
    pub description_en: &'static str,
    pub description_ko: &'static str,
    pub aliases: &'static [&'static str],
    pub commands: &'static [&'static str],
}

include!("sub_functions_generated.rs");

impl SubFunction {
    #[must_use]
    pub fn display_name(&self) -> String {
        self.display_name.to_owned()
    }
    #[must_use]
    pub fn prefix(&self) -> String {
        format!("[{}]", self.display_name())
    }
    #[must_use]
    pub fn announcement(&self, korean: bool) -> String {
        if korean {
            format!("{} 호출 — {}", self.korean, self.purpose_ko)
        } else {
            format!("Calling upon {} — {}", self.display_name(), self.purpose_en)
        }
    }
}
#[must_use]
pub fn find(name: &str) -> Option<&'static SubFunction> {
    SUB_FUNCTIONS.iter().find(|sub_function| {
        sub_function.name.eq_ignore_ascii_case(name)
            || sub_function.korean == name
            || sub_function
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    })
}

#[must_use]
pub fn command_owner(command: &str) -> Option<&'static str> {
    SUB_FUNCTIONS
        .iter()
        .find(|sub_function| sub_function.commands.contains(&command))
        .map(|sub_function| sub_function.name)
}

/// The key a sealed record stored its sub-function name under (OV170-072).
///
/// Records written before 0.17.0-test.9 use the old key (`god`, `requester_god`). Their digests
/// cover that key, so a record read with the old key is written back with it and its digest
/// still matches. New records use the current key only.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordKey {
    #[default]
    Current,
    Legacy,
}

/// One stored key of a sealed record: missing, or present with a name or `null`.
#[derive(Debug, Default)]
pub(crate) enum StoredName {
    #[default]
    Absent,
    Present(Option<String>),
}

impl StoredName {
    pub(crate) fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

impl serde::Serialize for StoredName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent | Self::Present(None) => serializer.serialize_none(),
            Self::Present(Some(name)) => serializer.serialize_some(name),
        }
    }
}

impl<'de> serde::Deserialize<'de> for StoredName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <Option<String> as serde::Deserialize>::deserialize(deserializer).map(Self::Present)
    }
}

/// Read a sub-function name stored under the current key or the old one, never both.
pub(crate) fn read_record_key(
    current: StoredName,
    legacy: StoredName,
    field: &str,
) -> Result<(Option<String>, RecordKey), String> {
    match (current, legacy) {
        (StoredName::Present(_), StoredName::Present(_)) => Err(format!(
            "record names both {field} and its old key; keep one"
        )),
        (StoredName::Absent, StoredName::Present(value)) => Ok((value, RecordKey::Legacy)),
        (StoredName::Present(value), StoredName::Absent) => Ok((value, RecordKey::Current)),
        (StoredName::Absent, StoredName::Absent) => Ok((None, RecordKey::Current)),
    }
}

/// The current and old key values to write for a name read with `key`.
pub(crate) fn write_record_key(value: Option<String>, key: RecordKey) -> (StoredName, StoredName) {
    match key {
        RecordKey::Current => (StoredName::Present(value), StoredName::Absent),
        RecordKey::Legacy => (StoredName::Absent, StoredName::Present(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sub_functions_aliases_and_korean_resolve_to_canonical_names() {
        for (alias, canonical) in [
            ("Minerva", "athena"),
            ("Hephaestus", "hephaistos"),
            ("Apollo", "apollon"),
            ("Eleuthia", "eileithyia"),
            ("Aether", "aither"),
            ("Venus", "aphrodite"),
        ] {
            assert_eq!(find(alias).unwrap().name, canonical);
        }
        for sub_function in SUB_FUNCTIONS {
            assert_eq!(find(sub_function.korean).unwrap().name, sub_function.name);
            assert_eq!(
                find(&sub_function.name.to_uppercase()).unwrap().name,
                sub_function.name
            );
            for alias in sub_function.aliases {
                assert_eq!(find(alias).unwrap().name, sub_function.name);
            }
        }
        assert!(find("unknown").is_none());
    }
    #[test]
    fn sub_functions_commands_have_one_owner_from_the_same_table() {
        let mut commands = std::collections::BTreeSet::new();
        for sub_function in SUB_FUNCTIONS {
            for command in sub_function.commands {
                assert!(commands.insert(command), "duplicate command: {command}");
                assert_eq!(command_owner(command), Some(sub_function.name));
            }
        }
        assert_eq!(command_owner("summon"), Some("poseidon"));
        assert_eq!(command_owner("unknown"), None);
    }
    #[test]
    fn sub_functions_ten_by_two_language_display_snapshots() {
        let expected_en = [
            "Calling upon Athena — planning",
            "Calling upon Artemis — research",
            "Calling upon Hephaistos — implementation",
            "Calling upon Apollon — knowledge",
            "Calling upon Eileithyia — setup",
            "Calling upon Poseidon — coordination",
            "Calling upon Demeter — writing",
            "Calling upon Aither — usage controls",
            "Calling upon Hades — cleanup",
            "Calling upon Aphrodite — design",
        ];
        let expected_ko = [
            "아테나 호출 — 계획",
            "아르테미스 호출 — 조사",
            "헤파이스토스 호출 — 구현",
            "아폴론 호출 — 지식",
            "에일레이티이아 호출 — 설정",
            "포세이돈 호출 — 조율",
            "데메테르 호출 — 글쓰기",
            "아이테르 호출 — 사용량 관리",
            "하데스 호출 — 정리",
            "아프로디테 호출 — 디자인",
        ];
        for (i, sub_function) in SUB_FUNCTIONS.iter().enumerate() {
            assert_eq!(sub_function.announcement(false), expected_en[i]);
            assert_eq!(sub_function.announcement(true), expected_ko[i]);
            assert_eq!(
                sub_function.prefix(),
                format!("[{}]", sub_function.display_name())
            );
        }
    }
}
