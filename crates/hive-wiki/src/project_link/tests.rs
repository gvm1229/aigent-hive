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

#[test]
fn only_the_same_key_or_the_user_makes_two_projects_one() {
    let base = record("a", &["zz-hive-key-1", "zz-hive-root-1", "zz-hive-name-1"]);
    let cases: [(&[&str], ProjectRelation); 6] = [
        (&["zz-hive-key-1", "zz-hive-root-1"], ProjectRelation::Same),
        (
            &["zz-hive-key-2", "zz-hive-root-1", "zz-hive-name-1"],
            ProjectRelation::Unsure,
        ),
        (
            &["zz-hive-key-2", "zz-hive-root-2", "zz-hive-name-1"],
            ProjectRelation::Different,
        ),
        (&["zz-hive-name-1"], ProjectRelation::Unsure),
        (&["zz-hive-name-2"], ProjectRelation::Different),
        (&["app"], ProjectRelation::Different),
    ];
    for (aliases, expected) in cases {
        assert_eq!(
            relation(&base, &record("b", aliases)),
            expected,
            "{aliases:?}"
        );
    }
    let mut other = record("b", &["zz-hive-key-1"]);
    let mut links = ProjectLinks::of(&other);
    links.not_same.insert(base.collection_id.clone());
    links.write(&mut other);
    assert_eq!(relation(&base, &other), ProjectRelation::Different);
    assert_eq!(relation(&other, &base), ProjectRelation::Different);
    other.kind = CollectionKind::Directory;
    assert_eq!(relation(&base, &other), ProjectRelation::Different);
}

#[test]
fn marks_of_this_computer_never_travel() {
    let marks = ProjectLinks {
        here: true,
        elsewhere: true,
        moved: true,
        ..ProjectLinks::default()
    };
    assert!(marks.aliases().iter().all(|alias| !may_travel(alias)));
    let mut known = record("a", &[]);
    assert!(!learn(&mut known, &marks.aliases()));
    assert_eq!(arrived(marks.aliases()), [ELSEWHERE]);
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
