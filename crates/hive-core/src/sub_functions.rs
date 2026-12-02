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
