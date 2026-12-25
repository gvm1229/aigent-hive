use super::*;

const HOME: Ipv4Addr = Ipv4Addr::new(203, 0, 114, 7);
const PROJECT: &str = "5e2211c17a3e5a48f5497de3";

fn list(entries: &str, count: usize) -> String {
    format!(r#"{{"links":[],"results":[{entries}],"totalCount":{count}}}"#)
}

fn arguments(step: &AccessStep) -> String {
    let AccessStep::Register(command) = step else {
        panic!("{step:?}")
    };
    format!("{} {}", command.program(), command.arguments().join(" "))
}

#[test]
fn only_a_public_address_is_taken_from_the_service() {
    let answer = public_address(|url, limit| {
        assert!(url.starts_with("https://") && limit < 100);
        Ok(b"203.0.114.7\n".to_vec())
    });
    assert_eq!(answer, Ok(HOME));
    for answer in [
        "",
        "<html>",
        "203.0.114.7 1.1.1.1",
        "10.0.0.1",
        "192.168.0.2",
        "127.0.0.1",
        "0.0.0.0",
        "100.64.1.1",
        "169.254.1.1",
        "255.255.255.255",
        "::1",
        "0.0.0.0/0",
    ] {
        assert_eq!(
            read_address(answer.as_bytes()),
            Err(CloudError::InvalidResponse),
            "{answer}"
        );
    }
}

#[test]
fn the_list_answers_yes_no_or_unknown() {
    let single = r#"{"cidrBlock":"203.0.114.7/32","ipAddress":"203.0.114.7","comment":"x"}"#;
    let range = r#"{"cidrBlock":"203.0.112.0/21"}"#;
    let other =
        r#"{"cidrBlock":"198.51.100.0/24"},{"awsSecurityGroup":"sg-1"},{"cidrBlock":"x/99"}"#;
    assert_eq!(listed(&list(single, 1), HOME), Listed::Yes);
    assert_eq!(listed(&list(range, 1), HOME), Listed::Yes);
    assert_eq!(
        listed(&list(r#"{"cidrBlock":"0.0.0.0/0"}"#, 1), HOME),
        Listed::Yes
    );
    assert_eq!(listed(&list(other, 3), HOME), Listed::No);
    assert_eq!(listed(&list("", 0), HOME), Listed::No);
    // More entries than shown, or no list at all.
    assert_eq!(listed(&list(other, 4), HOME), Listed::Unknown);
    for text in ["", "{}", r#"{"error":"login"}"#, "session expired"] {
        assert_eq!(listed(text, HOME), Listed::Unknown, "{text}");
    }
}

/// SB-51.
#[test]
fn nothing_is_added_without_consent() {
    for state in [Listed::Yes, Listed::No, Listed::Unknown] {
        for time in [AddressTime::Stays, AddressTime::SevenDays { now_unix: 0 }] {
            let step = next_step(PROJECT, HOME, state, AddressConsent::None, time).unwrap();
            assert!(!matches!(step, AccessStep::Register(_)), "{state:?}");
        }
    }
    let refused = atlas_access_command(PROJECT, HOME, None, false);
    assert_eq!(refused, Err(CommandRefusal::NotConfirmed));
    for (project, time) in [
        ("--currentIp", None),
        ("a b", None),
        (PROJECT, Some("1 --x")),
    ] {
        let refused = atlas_access_command(project, HOME, time, true);
        assert_eq!(refused, Err(CommandRefusal::InvalidValue));
    }
}

/// SB-50.
#[test]
fn a_changed_address_is_added_after_consent_and_only_that_address() {
    let again = |state, consent, time| next_step(PROJECT, HOME, state, consent, time).unwrap();
    for consent in [
        AddressConsent::WheneverItChanges,
        AddressConsent::ThisAddress,
    ] {
        assert_eq!(
            arguments(&again(Listed::No, consent, AddressTime::Stays)),
            format!(
                "atlas accessLists create 203.0.114.7 --type ipAddress --projectId {PROJECT} --comment Aigent Hive --output json"
            )
        );
        let days = AddressTime::SevenDays {
            now_unix: 1_798_118_553,
        };
        let command = arguments(&again(Listed::No, consent, days));
        assert!(command.contains("--deleteAfter 2026-12-31T"), "{command}");
        assert_eq!(again(Listed::Yes, consent, days), AccessStep::AlreadyListed);
        assert_eq!(again(Listed::Unknown, consent, days), AccessStep::SignIn);
    }
    assert_eq!(
        again(Listed::No, AddressConsent::None, AddressTime::Stays),
        AccessStep::Ask
    );
}

#[test]
fn times_are_written_in_utc() {
    assert_eq!(utc_time(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc_time(951_782_399), "2000-02-28T23:59:59Z");
    assert_eq!(utc_time(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(utc_time(4_102_444_799), "2099-12-31T23:59:59Z");
}

#[test]
fn notices_name_the_address_and_never_offer_to_let_everyone_in() {
    let command = atlas_access_command(PROJECT, HOME, None, true).unwrap();
    for step in [
        AccessStep::Register(command),
        AccessStep::Ask,
        AccessStep::SignIn,
        AccessStep::AlreadyListed,
    ] {
        for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
            let text = access_notice(&step, HOME, language);
            assert!(!text.contains("0.0.0.0"), "{text}");
            assert_eq!(
                text.contains("203.0.114.7"),
                step != AccessStep::SignIn,
                "{text}"
            );
        }
    }
    for language in [InterfaceLanguage::Ko, InterfaceLanguage::En] {
        assert!(address_service_notice(language).contains("checkip.amazonaws.com"));
    }
}
