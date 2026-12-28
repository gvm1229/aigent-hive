use super::*;
use crate::collection::{CollectionVisibility, COLLECTION_SCHEMA_VERSION, USER_ROOT_COLLECTION_ID};
use crate::shared::{
    canonical_root, register_project_atomic, KnowledgeLanguage, KnowledgeVisibility,
    RegisteredProject,
};
use std::fs;

fn record(seed: &str, aliases: &[&str]) -> CollectionRecord {
    CollectionRecord {
        collection_id: derive_collection_id("project", seed).unwrap(),
        kind: CollectionKind::RegisteredProject,
        state: CollectionState::Detached,
        aliases: aliases.iter().map(|&alias| alias.to_owned()).collect(),
        local_locator: None,
        source_project_id: Some(seed.to_owned()),
        default_visibility: CollectionVisibility::ProjectPrivate,
        explicitly_detached: false,
        extra_locators: Vec::new(),
    }
}

const ONE: &str = "1111111111111111";
const TWO: &str = "2222222222222222";

fn relation(left: &CollectionRecord, right: &CollectionRecord) -> ProjectRelation {
    ProjectIndex::new([left, right]).relation(0, 1)
}

/// `k1 r1 n1`: key, root and name, each by one digit.
fn found(text: &str) -> ProjectEvidence {
    let mut evidence = ProjectEvidence::default();
    for part in text.split_whitespace() {
        let digest = part[1..].repeat(64);
        match &part[..1] {
            "k" => evidence.keys.insert(digest),
            "r" => evidence.roots.insert(digest),
            _ => evidence.name.replace(digest).is_none(),
        };
    }
    evidence
}

fn with(seed: &str, members: &[(&str, &str)]) -> CollectionRecord {
    let mut record = record(seed, &["app"]);
    let mut links = ProjectLinks::default();
    for (member, evidence) in members {
        links.members.insert((*member).to_owned(), found(evidence));
    }
    links.write(&mut record);
    assert_eq!(ProjectLinks::of(&record), links);
    record
}

#[test]
fn only_the_same_key_or_the_user_makes_two_projects_one() {
    let base = with("a", &[(ONE, "k1 r1 n1")]);
    for (evidence, expected) in [
        ("k1 r1", ProjectRelation::Same),
        ("k2 r1 n1", ProjectRelation::Unsure),
        ("k2 r2 n1", ProjectRelation::Different),
        ("n1", ProjectRelation::Unsure),
        ("n2", ProjectRelation::Different),
        ("", ProjectRelation::Different),
    ] {
        let other = with("b", &[(TWO, evidence)]);
        assert_eq!(relation(&base, &other), expected, "{evidence}");
        assert_eq!(relation(&other, &base), expected, "{evidence}");
    }
}

#[test]
fn the_latest_statement_counts_and_a_tie_keeps_apart() {
    let mut registry = CollectionRegistry {
        schema_version: COLLECTION_SCHEMA_VERSION,
        collections: vec![with("a", &[(ONE, "k1")]), with("b", &[(TWO, "k1")])],
    };
    let ids = registry
        .collections
        .iter()
        .map(|record| record.collection_id.clone())
        .collect::<Vec<_>>();
    let now = |registry: &CollectionRegistry| {
        relation(&registry.collections[0], &registry.collections[1])
    };
    for (own, other, answer, expected) in [
        (0, 1, ProjectAnswer::Different, ProjectRelation::Different),
        (1, 0, ProjectAnswer::Same, ProjectRelation::Same),
        (0, 1, ProjectAnswer::Ask, ProjectRelation::Unsure),
        (1, 0, ProjectAnswer::Different, ProjectRelation::Different),
    ] {
        state(&mut registry, &ids[own], &ids[other], answer);
        assert_eq!(now(&registry), expected);
    }
    let mut links = ProjectLinks::of(&registry.collections[0]);
    links
        .answers
        .insert(ids[1].clone(), (4, ProjectAnswer::Same));
    links.write(&mut registry.collections[0]);
    assert_eq!(now(&registry), ProjectRelation::Different);
}

/// A repository that two separated projects share joins neither without the user.
#[test]
fn a_third_project_never_bridges_two_that_are_apart() {
    let mut registry = CollectionRegistry {
        schema_version: COLLECTION_SCHEMA_VERSION,
        collections: ["a", "b", "c"]
            .map(|seed| with(seed, &[(ONE, "k1")]))
            .to_vec(),
    };
    let ids = registry
        .collections
        .iter()
        .map(|record| record.collection_id.clone())
        .collect::<Vec<_>>();
    let group = |registry: &CollectionRegistry, start: usize| {
        let index = ProjectIndex::new(&registry.collections);
        let mut found = index
            .same_project(start, &|_| true)
            .into_iter()
            .map(|at| index.record(at).collection_id.clone())
            .collect::<Vec<_>>();
        found.sort();
        found
    };
    assert_eq!(group(&registry, 0).len(), 3);
    state(&mut registry, &ids[0], &ids[1], ProjectAnswer::Different);
    assert_eq!(group(&registry, 2), [ids[2].clone()]);
    state(&mut registry, &ids[2], &ids[0], ProjectAnswer::Same);
    let mut joined = vec![ids[0].clone(), ids[2].clone()];
    joined.sort();
    assert_eq!(group(&registry, 2), joined);
    assert_eq!(group(&registry, 0), joined);
    assert_eq!(group(&registry, 1), [ids[1].clone()]);
}

#[test]
fn a_folder_belongs_to_a_cloud_project_only_with_proof_or_an_answer() {
    let id = "collection-x";
    let me = |now: &str| CloudProjects {
        member: ONE.to_owned(),
        evidence: BTreeMap::from([(id.to_owned(), found(now))]),
        ..CloudProjects::default()
    };
    let cloud = |members: &[(&str, &str)]| ProjectLinks::of(&with("a", members));
    for (now, members, agreed, doubt) in [
        // Accepted and unchanged, also without an address.
        ("k1 r1", &[(ONE, "k1 r1"), (TWO, "k2 r1")][..], true, false),
        ("n1", &[(ONE, "n1"), (TWO, "n1")], true, false),
        // The address is another one, is gone, or was added against the other computer's.
        ("k2 r1", &[(ONE, "k1 r1"), (TWO, "k1 r1")], true, true),
        ("r1", &[(ONE, "k1 r1"), (TWO, "k1 r1")], true, true),
        ("k2 r1", &[(ONE, "r1"), (TWO, "k1 r1")], true, true),
        ("k2 r1", &[(ONE, "r1"), (TWO, "r1")], true, false),
        ("k1 r1", &[(ONE, "r1"), (TWO, "k1 r1")], true, false),
        // Another history, or a history where there was none.
        ("r2", &[(ONE, "r1"), (TWO, "r1")], true, true),
        ("r2 n1", &[(ONE, "n1"), (TWO, "r1 n1")], true, true),
        // Alone, nothing can mix.
        ("k2 r2", &[(ONE, "k1 r1")], true, false),
        // Never accepted.
        ("k1 r1", &[(TWO, "k1 r1")], false, false),
        ("k2 r1", &[(TWO, "k1 r1")], false, true),
        ("k2 r1", &[], false, true),
        ("k2 r1", &[], true, false),
    ] {
        let found = me(now).in_doubt(id, &cloud(members), None, agreed, false, false);
        assert_eq!(found, doubt, "{now} {members:?}");
    }
    // An answer counts for the evidence it was given for, and until the folder leaves.
    let mut mine = me("k2 r1");
    let mut links = cloud(&[(TWO, "k1 r1")]);
    let answer = ConfirmedProject {
        evidence: found("k2 r1").digest(),
        after: 0,
    };
    mine.confirmed.insert(id.to_owned(), answer);
    assert!(!mine.in_doubt(id, &links, None, true, true, false));
    links.left.insert(ONE.to_owned(), 1);
    assert!(mine.in_doubt(id, &links, None, true, false, false));
    // A computer that left does not come back by its address alone.
    assert!(me("k1 r1").in_doubt(id, &links, None, true, false, false));
    // Another computer with a copy of this user folder wrote under the same name.
    let copied = cloud(&[(ONE, "k3 r1")]);
    assert!(me("k1 r1").in_doubt(id, &copied, Some(&found("k1 r1")), true, false, false));
}

#[test]
fn marks_of_this_computer_never_travel() {
    let marks = ProjectLinks {
        here: true,
        elsewhere: true,
        moved: true,
        careful: true,
        from: Some(record("b", &[]).collection_id),
        folder: Some("1".repeat(64)),
        cloud: Some("2".repeat(64)),
        ..ProjectLinks::default()
    };
    assert_eq!(marks.aliases().len(), 7);
    assert!(marks.aliases().iter().all(|alias| !may_travel(alias)));
    assert_eq!(arrived(marks.aliases(), ""), [ELSEWHERE]);
}

/// What one cloud said waits for the return to it and never shows up in another one.
#[test]
fn every_cloud_keeps_its_own_marks() {
    let (first, second) = ("1".repeat(64), "2".repeat(64));
    let other = record("b", &[]).collection_id;
    let mut known = with("a", &[(TWO, "k1 r1")]);
    let mut links = ProjectLinks::of(&known);
    links.cloud = Some(first.clone());
    links.here = true;
    links.careful = true;
    links.folder = Some("3".repeat(64));
    links.from = Some(other.clone());
    links.left.insert(ONE.to_owned(), 2);
    links
        .answers
        .insert(other.clone(), (3, ProjectAnswer::Different));
    links.write(&mut known);
    let mut registry = CollectionRegistry {
        schema_version: COLLECTION_SCHEMA_VERSION,
        collections: vec![known],
    };
    let mut saved = SavedLinks::new();
    enter_cloud(&mut registry, &second, &mut saved);
    let alone = ProjectLinks {
        here: true,
        careful: true,
        folder: links.folder.clone(),
        cloud: Some(second.clone()),
        ..ProjectLinks::default()
    };
    assert_eq!(ProjectLinks::of(&registry.collections[0]), alone);
    enter_cloud(&mut registry, &first, &mut saved);
    // Who uses the project now is what the cloud says.
    links.members.clear();
    assert_eq!(ProjectLinks::of(&registry.collections[0]), links);
    enter_cloud(&mut registry, &second, &mut saved);
    assert_eq!(ProjectLinks::of(&registry.collections[0]), alone);
}

/// The user once said no about a folder. That stays with the folder in every cloud, never leaves
/// this computer, and only takes proof away.
#[test]
fn a_careful_folder_is_only_connected_by_an_answer() {
    let place = CloudProjects {
        member: ONE.to_owned(),
        evidence: BTreeMap::from([("a".to_owned(), found("k1 r1"))]),
        ..CloudProjects::default()
    };
    let mut own = record("a", &[]);
    let mut links = ProjectLinks {
        here: true,
        careful: true,
        ..ProjectLinks::default()
    };
    place.sign("a", &mut links, true, true);
    links.write(&mut own);
    // Its entry says no address, as that of a folder without one.
    assert_eq!(ProjectLinks::of(&own).members[ONE], found("r1"));
    let sent = joined_aliases(&[], &own, &place, true);
    assert!(!sent.iter().any(|alias| alias.contains("careful")));
    let stranger = with("b", &[(TWO, "k1 r1")]);
    assert_eq!(relation(&own, &stranger), ProjectRelation::Unsure);
    // Also over a computer that shares the project of the folder and says its own address.
    let shared = with("c", &[(ONE, "r1"), (TWO, "k1 r1")]);
    assert_eq!(relation(&shared, &stranger), ProjectRelation::Unsure);
    // The same name proves nothing either, on both sides.
    let doubt = |me: &CloudProjects, members: &[(&str, &str)], careful| {
        me.in_doubt(
            "a",
            &ProjectLinks::of(&with("a", members)),
            None,
            true,
            false,
            careful,
        )
    };
    assert!(doubt(&place, &[(TWO, "k1 r1")], true));
    assert!(!doubt(&place, &[(TWO, "k1 r1")], false));
    let other = CloudProjects {
        member: TWO.to_owned(),
        ..place.clone()
    };
    assert!(doubt(&other, &[(ONE, "r1")], false));
    // A project it belongs to goes on until the folder changes.
    let mut known = place;
    known.seen.insert("a".to_owned(), found("k1 r1"));
    let members = [(ONE, "r1"), (TWO, "k1 r1")];
    assert!(!doubt(&known, &members, true));
    known.evidence.insert("a".to_owned(), found("k2 r1"));
    assert!(doubt(&known, &members, true));

    let mut registry = CollectionRegistry {
        schema_version: COLLECTION_SCHEMA_VERSION,
        collections: vec![own],
    };
    let mut saved = SavedLinks::new();
    for cloud in ["1", "2", "1"] {
        enter_cloud(&mut registry, &cloud.repeat(64), &mut saved);
        assert!(ProjectLinks::of(&registry.collections[0]).careful);
    }
    // "The same" is about one project and takes nothing back.
    registry.collections.push(stranger);
    let ids = [0, 1].map(|at: usize| registry.collections[at].collection_id.clone());
    state(&mut registry, &ids[0], &ids[1], ProjectAnswer::Same);
    assert!(ProjectLinks::of(&registry.collections[0]).careful);
}

/// The number of comparisons grows with the projects, not with their square.
#[test]
fn many_projects_are_compared_only_with_their_likes() {
    let digest = |text: String| sha256_digest(text.as_bytes())["sha256:".len()..].to_owned();
    let count = |projects: usize| {
        let mut records = Vec::new();
        for number in 0..projects {
            // Each one on two computers, with the same address.
            for (member, seed) in [(ONE, "a"), (TWO, "b")] {
                let mut record = record(&format!("{seed}{number}"), &[]);
                let evidence = ProjectEvidence {
                    keys: BTreeSet::from([digest(format!("k{number}"))]),
                    roots: BTreeSet::from([digest(format!("r{number}"))]),
                    name: Some(digest(format!("n{number}"))),
                };
                let mut links = ProjectLinks::default();
                links.members.insert(member.to_owned(), evidence);
                links.write(&mut record);
                records.push(record);
            }
        }
        let index = ProjectIndex::new(&records);
        for at in index.places() {
            assert_eq!(index.same_project(at, &|_| true).len(), 2);
            assert_eq!(index.related(at).len(), 1);
        }
        index.compared()
    };
    let (few, many) = (count(20), count(200));
    assert_eq!(many, few * 10);
    assert!(many <= 200 * 2 * 8, "{many}");
}

/// The cloud is untrusted input, and a newer Hive may write marks this one does not know.
#[test]
fn unknown_marks_are_kept_and_say_nothing() {
    let odd = [
        "zz-hive-at-",
        "zz-hive-at-short",
        "zz-hive-at-\u{d55c}\u{ae00}\u{d55c}\u{ae00}\u{d55c}1",
        "zz-hive-is-1-1",
        "zz-hive-not-x",
        "zz-hive-out-1111111111111111-many",
        "zz-hive-later-mark",
    ];
    let mut known = record("a", &odd);
    let links = ProjectLinks::of(&known);
    assert!(links.members.is_empty() && links.answers.is_empty() && links.left.is_empty());
    links.write(&mut known);
    assert_eq!(known.aliases.len(), odd.len());
}

#[test]
fn a_new_folder_never_takes_the_id_of_another_computers_project() {
    let home = tempfile::tempdir().unwrap();
    let user = canonical_root(home.path()).unwrap();
    let folder = user.join("code");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(user.join(".hive/config")).unwrap();
    let id = project_id_for(&user, &folder).unwrap();
    assert_eq!(id, path_id(&folder, 0).unwrap());

    let store = RagStore::open(&user).unwrap();
    store.ensure_registry().unwrap();
    store
        .update_project_links(|registry| {
            assert_eq!(registry.schema_version, COLLECTION_SCHEMA_VERSION);
            registry.collections.push(record(&id, &[ELSEWHERE]));
        })
        .unwrap();
    let own = project_id_for(&user, &folder).unwrap();
    assert_ne!(own, id);

    crate::shared::ensure_project_registry(&user).unwrap();
    let entry = RegisteredProject {
        id: own.clone(),
        root: folder.clone(),
        enabled: true,
        language: KnowledgeLanguage::Both,
        visibility: KnowledgeVisibility::ProjectPrivate,
    };
    register_project_atomic(&user, entry, true).unwrap();
    // Setup asks again every time and has to get the same answer.
    assert_eq!(project_id_for(&user, &folder).unwrap(), own);
    let registry = store.load_registry().unwrap();
    let attached = registry
        .collections
        .iter()
        .filter(|one| one.state == CollectionState::Attached)
        .filter(|one| one.collection_id != USER_ROOT_COLLECTION_ID)
        .map(|one| one.source_project_id.clone().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(attached, [own]);
}
