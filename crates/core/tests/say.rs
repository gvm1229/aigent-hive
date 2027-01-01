use hive_core::{Language, Notice, Role, say};

#[test]
fn a_message_is_told_in_the_users_language_with_its_parts_in_place() {
    let ko = |text: &str| say(Language::Ko, text);
    assert_eq!(ko("there is no fact deploy-day"), "지식 deploy-day이(가) 없습니다");
    assert_eq!(ko("ok       Codex: hooks"), "정상       Codex: 훅이 설치돼 있습니다");
    assert_eq!(ko("7 days 82%, resets in 3 hours"), "7일 한도 82%, 3시간 뒤 초기화");
    assert_eq!(ko("  commitment  Store an instruction"), "  commitment  지침 저장");
    assert_eq!(ko("something Hive never said"), "something Hive never said");
    assert_eq!(say(Language::En, "Forgotten."), "Forgotten.");
}

#[test]
fn every_part_of_hive_tells_what_it_did_and_why() {
    for role in Role::all() {
        assert_ne!(say(Language::Ko, &role.does), role.does, "{}", role.name);
        let block = role.block(Language::Ko, "wrap-up", "왜", "끝");
        assert!(block.contains(&role.title) && block.contains("wrap-up"));
    }
    let notice = Notice::new("hades", "Stopped a command", "a.txt is protected", "nothing");
    assert!(notice.line(Language::En).contains("Hades"));
    assert!(notice.line(Language::Ko).contains("a.txt은(는) 보호하는 파일입니다"));
    assert!(Role::find("Hades").is_ok() && Role::find("nobody").is_err());
}
