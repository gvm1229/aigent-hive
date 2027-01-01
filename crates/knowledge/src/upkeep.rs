//! What a person should look at in the store. It only reports. The user decides.

use std::collections::BTreeSet;

use crate::Fact;
use crate::store::alike;
use crate::words::words;

/// One thing to look at.
#[derive(Debug, PartialEq, Eq)]
pub enum Concern {
    /// Its last day is over.
    Ended(String),
    /// These two say nearly the same.
    Double(String, String),
    /// These two are about the same subject and say different things.
    Differ(String, String),
    /// It links to a fact that does not exist.
    Broken(String, String),
    /// Nothing says where it comes from.
    NoSource(String),
    /// A search in the other language misses it.
    Unnamed(String),
}

/// Looks at every fact, also those that ended.
pub(crate) fn concerns(facts: &[Fact], today: &str) -> Vec<Concern> {
    let mut found = Vec::new();
    let keys: BTreeSet<&str> = facts.iter().map(|fact| fact.key.as_str()).collect();
    let subjects: Vec<Vec<String>> =
        facts.iter().map(|fact| words(&format!("{} {}", fact.key, fact.names.join(" ")))).collect();
    let texts: Vec<Vec<String>> = facts.iter().map(|fact| words(&fact.text)).collect();
    for (index, fact) in facts.iter().enumerate() {
        let key = || fact.key.clone();
        if !fact.holds(today) {
            found.push(Concern::Ended(key()));
            continue;
        }
        for link in fact.links().into_iter().filter(|link| !keys.contains(link)) {
            found.push(Concern::Broken(key(), link.to_owned()));
        }
        // A page repeats its facts on purpose.
        for (other, later) in facts.iter().enumerate().skip(index + 1) {
            if fact.title.is_some() || later.title.is_some() || !later.holds(today) {
                continue;
            }
            if alike(&texts[index], &texts[other]) >= 0.6 {
                found.push(Concern::Double(key(), later.key.clone()));
            } else if alike(&subjects[index], &subjects[other]) >= 0.6 {
                found.push(Concern::Differ(key(), later.key.clone()));
            }
        }
        if fact.from.is_none() {
            found.push(Concern::NoSource(key()));
        }
        if fact.names.is_empty() {
            found.push(Concern::Unnamed(key()));
        }
    }
    found
}
