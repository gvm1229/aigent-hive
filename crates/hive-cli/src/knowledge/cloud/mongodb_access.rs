//! The list of internet addresses that may reach an Atlas project (OV170-285).
//!
//! Atlas lets in only listed addresses, and a computer gets a new one at another place. This
//! module finds the present address, compares it with the list and decides the next step. It
//! never adds an address without the user's consent and never proposes to let everyone in.

use super::cost::{atlas_access_command, CloudCommand, CommandRefusal};
use super::store::CloudError;
use crate::user_setup::InterfaceLanguage;
use serde::Deserialize;
use std::net::Ipv4Addr;

/// Amazon's public service answers with the address the question came from, and nothing else.
/// Atlas' own `--currentIp` failed in the test of OV170-277.
const ADDRESS_SERVICE: &str = "https://checkip.amazonaws.com/";
const MAX_ADDRESS_BYTES: u64 = 64;
const TEMPORARY_SECONDS: i64 = 7 * 24 * 60 * 60;

/// What the user said about adding addresses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AddressConsent {
    /// Asked once while connecting: Hive may add the address whenever it changes.
    WheneverItChanges,
    /// Yes for this one address.
    ThisAddress,
    /// Not asked, or refused.
    None,
}

/// How long an address stays on the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AddressTime {
    /// Home or work: coming back needs no new entry.
    Stays,
    /// A place for a few days: Atlas removes the entry after seven days.
    SevenDays { now_unix: i64 },
}

/// Ask for the present public address, with `mongodb_program::download`. The caller has shown
/// [`address_service_notice`] first.
pub(crate) fn public_address(
    download: impl FnOnce(&str, u64) -> Result<Vec<u8>, CloudError>,
) -> Result<Ipv4Addr, CloudError> {
    read_address(&download(ADDRESS_SERVICE, MAX_ADDRESS_BYTES)?)
}

fn read_address(answer: &[u8]) -> Result<Ipv4Addr, CloudError> {
    let address: Ipv4Addr = std::str::from_utf8(answer)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .ok_or(CloudError::InvalidResponse)?;
    let [first, second, ..] = address.octets();
    // Inner, reserved and shared (100.64/10) addresses can never be the public one.
    let inner = address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        || first == 0
        || first >= 224
        || (first == 100 && (64..128).contains(&second));
    if inner {
        Err(CloudError::InvalidResponse)
    } else {
        Ok(address)
    }
}

/// Whether the list lets an address in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Listed {
    Yes,
    No,
    /// The list could not be read completely, for example after the sign-in ran out.
    Unknown,
}

/// Read the output of `atlas accessLists list`.
pub(crate) fn listed(list_json: &str, address: Ipv4Addr) -> Listed {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct List {
        #[serde(default)]
        results: Vec<Entry>,
        total_count: Option<usize>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        cidr_block: Option<String>,
        ip_address: Option<String>,
    }
    let Ok(list) = serde_json::from_str::<List>(list_json) else {
        return Listed::Unknown;
    };
    let found = list.results.iter().any(|entry| {
        [&entry.cidr_block, &entry.ip_address]
            .into_iter()
            .flatten()
            .any(|block| covers(block, address))
    });
    match (found, list.total_count) {
        (true, _) => Listed::Yes,
        (false, Some(count)) if count == list.results.len() => Listed::No,
        (false, _) => Listed::Unknown,
    }
}

fn covers(block: &str, address: Ipv4Addr) -> bool {
    let (start, length) = block.split_once('/').unwrap_or((block, "32"));
    let (Ok(start), Ok(length)) = (start.parse::<Ipv4Addr>(), length.parse::<u32>()) else {
        return false;
    };
    let mask = match length {
        0 => 0,
        1..=32 => u32::MAX << (32 - length),
        _ => return false,
    };
    u32::from(start) & mask == u32::from(address) & mask
}

/// What to do after [`CloudError::AddressNotAllowed`].
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum AccessStep {
    /// The user agreed: run this command, then try again.
    Register(CloudCommand),
    /// Ask the user whether to add the address.
    Ask,
    /// The user signs in to the Atlas CLI once, then this decision is made again.
    SignIn,
    /// The address is on the list, so something else is wrong. A new entry can also need a
    /// minute until it works.
    AlreadyListed,
}

pub(crate) fn next_step(
    project_id: &str,
    address: Ipv4Addr,
    listed: Listed,
    consent: AddressConsent,
    time: AddressTime,
) -> Result<AccessStep, CommandRefusal> {
    match (listed, consent) {
        (Listed::Yes, _) => Ok(AccessStep::AlreadyListed),
        (Listed::Unknown, _) => Ok(AccessStep::SignIn),
        (Listed::No, AddressConsent::None) => Ok(AccessStep::Ask),
        (Listed::No, AddressConsent::WheneverItChanges | AddressConsent::ThisAddress) => {
            let end = match time {
                AddressTime::Stays => None,
                AddressTime::SevenDays { now_unix } => Some(utc_time(now_unix + TEMPORARY_SECONDS)),
            };
            atlas_access_command(project_id, address, end.as_deref(), true)
                .map(AccessStep::Register)
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ`, with the usual count of days from March.
fn utc_time(unix: i64) -> String {
    let (days, seconds) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * from_march + 2) / 5 + 1;
    let month = if from_march < 10 {
        from_march + 3
    } else {
        from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// What the user must know before [`public_address`] runs.
pub(crate) const fn address_service_notice(language: InterfaceLanguage) -> &'static str {
    match language {
        InterfaceLanguage::Ko => {
            "지금 장소의 인터넷 주소를 알아내려고 Amazon의 공개 서비스(checkip.amazonaws.com)에 한 번 접속합니다. 지식과 이름은 보내지 않습니다."
        }
        InterfaceLanguage::En => {
            "To find the internet address of this place, Hive asks Amazon's public service (checkip.amazonaws.com) once. It sends no knowledge and no name."
        }
    }
}

/// Tell the user why MongoDB cannot be reached and what fixes it.
pub(crate) fn access_notice(
    step: &AccessStep,
    address: Ipv4Addr,
    language: InterfaceLanguage,
) -> String {
    let ko = language == InterfaceLanguage::Ko;
    let place = if ko {
        format!("지금 장소의 인터넷 주소 {address}이(가) MongoDB의 허용 목록에 없습니다.")
    } else {
        format!("The internet address of this place, {address}, is not on MongoDB's list.")
    };
    let local = if ko {
        "이 컴퓨터의 지식은 그대로 쓸 수 있습니다."
    } else {
        "The knowledge on this computer keeps working."
    };
    match (step, ko) {
        (AccessStep::Register(_), true) => {
            format!("{place} 미리 동의한 대로 Hive가 이 주소만 등록합니다.")
        }
        (AccessStep::Register(_), false) => {
            format!("{place} Hive adds only this address, as you agreed.")
        }
        (AccessStep::Ask, true) => {
            format!("{place} 등록하면 바로 동기화할 수 있습니다. 계속 쓸 장소인지, 7일 뒤 지울 임시 장소인지 고릅니다. {local}")
        }
        (AccessStep::Ask, false) => {
            format!("{place} Adding it lets sync continue. Choose whether you stay at this place or the entry goes away after 7 days. {local}")
        }
        (AccessStep::SignIn, true) => {
            format!("MongoDB가 지금 장소의 접속을 받지 않습니다. 허용 목록을 확인하려면 Atlas에 한 번 로그인해야 합니다. 로그인하면 Hive가 이어서 확인합니다. {local}")
        }
        (AccessStep::SignIn, false) => {
            format!("MongoDB does not accept connections from this place. Sign in to Atlas once so that Hive can check its list. Hive continues after that. {local}")
        }
        (AccessStep::AlreadyListed, true) => {
            format!("인터넷 주소 {address}은(는) 이미 허용 목록에 있습니다. 방금 등록했다면 1분쯤 뒤에 다시 시도합니다. {local}")
        }
        (AccessStep::AlreadyListed, false) => {
            format!("The internet address {address} is already on the list. If it was just added, Hive tries again in about a minute. {local}")
        }
    }
}

#[cfg(test)]
#[path = "mongodb_access_tests.rs"]
mod tests;
