use super::CloudDecision::{KeepLocal, UseCloud};
use super::*;

const PATH: &str = ".hive/portable/collections/user-root/Claims/a.md";

fn digest(text: &str) -> String {
    hive_core::sha256_digest(text.as_bytes())
}

fn item(path: &str, text: Option<&str>, version: u64) -> CloudItem {
    CloudItem {
        path: path.to_owned(),
        collection_id: "user-root".to_owned(),
        content: text.unwrap_or_default().to_owned(),
        sha256: digest(text.unwrap_or_default()),
        version,
        deleted: text.is_none(),
    }
}

fn base(text: Option<&str>, version: u64) -> CloudBase {
    CloudBase {
        version,
        sha256: text.map(digest),
    }
}

/// Decide one path. `agreed` is the base; `cloud` is a newer change, `None` when unchanged.
fn step(
    local: Option<&str>,
    agreed: Option<CloudBase>,
    cloud: Option<CloudItem>,
    decision: Option<CloudDecision>,
    policy: CloudPolicy,
) -> CloudStep {
    let state = CloudState {
        base: agreed
            .map(|agreed| (PATH.to_owned(), agreed))
            .into_iter()
            .collect(),
        ..CloudState::default()
    };
    let local = local
        .map(|text| (PATH.to_owned(), digest(text)))
        .into_iter()
        .collect();
    plan_cloud(&CloudPlanInput {
        local: &local,
        unobserved: &|_| false,
        state: &state,
        pulled: &cloud.into_iter().collect::<Vec<_>>(),
        decisions: &decision
            .map(|decision| (PATH.to_owned(), decision))
            .into_iter()
            .collect(),
        policy,
    })
    .steps
    .get(PATH)
    .copied()
    .unwrap_or(CloudStep::Settled)
}

fn plain(local: Option<&str>, agreed: Option<CloudBase>, cloud: Option<CloudItem>) -> CloudStep {
    step(local, agreed, cloud, None, CloudPolicy::default())
}

#[test]
fn every_row_of_the_merge_table() {
    let old = || Some(base(Some("old"), 3));
    let cloud = |text| Some(item(PATH, text, 7));
    assert_eq!(plain(Some("old"), old(), None), CloudStep::Settled);
    assert_eq!(
        plain(Some("new"), old(), None),
        CloudStep::Upload { base_version: 3 }
    );
    assert_eq!(
        plain(Some("old"), old(), cloud(Some("new"))),
        CloudStep::Download
    );
    assert_eq!(
        plain(Some("new"), old(), cloud(Some("new"))),
        CloudStep::Record
    );
    assert_eq!(
        plain(Some("here"), old(), cloud(Some("there"))),
        CloudStep::Merge { base_version: 7 }
    );
    assert_eq!(
        plain(None, old(), None),
        CloudStep::DeleteCloud { base_version: 3 }
    );
    assert_eq!(
        plain(Some("old"), old(), cloud(None)),
        CloudStep::DeleteLocal
    );
    assert_eq!(plain(None, old(), cloud(None)), CloudStep::Record);
    assert_eq!(
        plain(Some("new"), old(), cloud(None)),
        CloudStep::Conflict(CloudConflictKind::DeletedInCloud)
    );
    assert_eq!(
        plain(None, old(), cloud(Some("new"))),
        CloudStep::Conflict(CloudConflictKind::DeletedHere)
    );
}

#[test]
fn a_path_without_a_base_never_deletes_anything() {
    let cloud = |text| Some(item(PATH, text, 7));
    assert_eq!(
        plain(Some("mine"), None, None),
        CloudStep::Upload { base_version: 0 }
    );
    assert_eq!(
        plain(None, None, cloud(Some("theirs"))),
        CloudStep::Download
    );
    assert_eq!(plain(None, None, cloud(None)), CloudStep::Record);
    assert_eq!(
        plain(Some("mine"), None, cloud(None)),
        CloudStep::Conflict(CloudConflictKind::DeletedInCloud)
    );
    assert_eq!(
        plain(Some("mine"), None, cloud(Some("theirs"))),
        CloudStep::Merge { base_version: 7 }
    );
}

#[test]
fn a_file_written_again_after_a_deletion_replaces_the_marker() {
    assert_eq!(
        plain(Some("again"), Some(base(None, 5)), None),
        CloudStep::Upload { base_version: 5 }
    );
}

#[test]
fn answers_apply_only_where_a_choice_is_needed() {
    let old = || Some(base(Some("old"), 3));
    let answer = |local, cloud, decision| {
        step(
            local,
            old(),
            Some(item(PATH, cloud, 7)),
            Some(decision),
            CloudPolicy::default(),
        )
    };
    assert_eq!(
        answer(Some("here"), Some("there"), KeepLocal),
        CloudStep::Upload { base_version: 7 }
    );
    assert_eq!(
        answer(Some("here"), Some("there"), UseCloud),
        CloudStep::Download
    );
    assert_eq!(
        answer(None, Some("there"), KeepLocal),
        CloudStep::DeleteCloud { base_version: 7 }
    );
    assert_eq!(answer(Some("here"), None, UseCloud), CloudStep::DeleteLocal);
    // Not a conflict: the answer must not turn a plain download into an upload.
    assert_eq!(
        answer(Some("old"), Some("there"), KeepLocal),
        CloudStep::Download
    );
}

#[test]
fn local_only_paths_wait_when_an_older_computer_joins() {
    let joining = CloudPolicy {
        hold_local_only: true,
        ..CloudPolicy::default()
    };
    assert_eq!(
        step(Some("mine"), None, None, None, joining),
        CloudStep::Hold
    );
    assert_eq!(
        step(
            Some("mine"),
            None,
            None,
            Some(CloudDecision::KeepLocal),
            joining
        ),
        CloudStep::Upload { base_version: 0 }
    );
    let state = CloudState {
        held: BTreeSet::from([PATH.to_owned()]),
        ..CloudState::default()
    };
    let local = BTreeMap::from([(PATH.to_owned(), digest("mine"))]);
    let plan = plan_cloud(&CloudPlanInput {
        local: &local,
        unobserved: &|_| false,
        state: &state,
        pulled: &[],
        decisions: &BTreeMap::new(),
        policy: CloudPolicy::default(),
    });
    assert_eq!(plan.steps[PATH], CloudStep::Hold, "the wait is remembered");
    assert!(plan.next_state(&state).held.contains(PATH));
}

#[test]
fn an_invisible_folder_is_not_a_deletion_and_catches_up_later() {
    let state = CloudState {
        last_version: 3,
        base: BTreeMap::from([(PATH.to_owned(), base(Some("old"), 3))]),
        ..CloudState::default()
    };
    let changed = [item(PATH, Some("new"), 7)];
    let plan = plan_cloud(&CloudPlanInput {
        local: &BTreeMap::new(),
        unobserved: &|_| true,
        state: &state,
        pulled: &changed,
        decisions: &BTreeMap::new(),
        policy: CloudPolicy::default(),
    });
    assert_eq!(plan.steps[PATH], CloudStep::Skip);
    let next = plan.next_state(&state);
    assert_eq!(next.base, state.base);
    assert_eq!(next.pull_from(&|_| true), 7, "still invisible");
    assert_eq!(next.pull_from(&|_| false), 0, "visible again: compare all");
}

#[test]
fn mass_deletion_is_noticed_on_both_sides() {
    let paths = (0..40).map(|n| format!("p{n}")).collect::<Vec<_>>();
    let state = CloudState {
        base: paths
            .iter()
            .map(|path| (path.clone(), base(Some("x"), 1)))
            .collect(),
        ..CloudState::default()
    };
    let plan = |kept: usize| {
        let local = paths[..kept]
            .iter()
            .map(|path| (path.clone(), digest("x")))
            .collect();
        plan_cloud(&CloudPlanInput {
            local: &local,
            unobserved: &|_| false,
            state: &state,
            pulled: &[],
            decisions: &BTreeMap::new(),
            policy: CloudPolicy::default(),
        })
        .is_mass_delete(kept, &state, &|_| false)
    };
    assert!(!plan(30), "ten deletions pass");
    assert!(plan(29), "eleven of forty need a confirmation");
    let local = paths
        .iter()
        .map(|path| (path.clone(), digest("x")))
        .collect::<BTreeMap<_, _>>();
    let gone = paths[..11]
        .iter()
        .map(|path| item(path, None, 9))
        .collect::<Vec<_>>();
    assert!(plan_cloud(&CloudPlanInput {
        local: &local,
        unobserved: &|_| false,
        state: &state,
        pulled: &gone,
        decisions: &BTreeMap::new(),
        policy: CloudPolicy::default(),
    })
    .is_mass_delete(40, &state, &|_| false));
}

/// Small model of the cloud tables and of computers that hold plain text by path.
#[derive(Default)]
struct Cloud {
    version: u64,
    items: BTreeMap<String, CloudItem>,
}

impl Cloud {
    fn push(&mut self, path: &str, text: Option<&str>, base_version: u64) -> Option<u64> {
        if self.items.get(path).map_or(0, |item| item.version) != base_version {
            return None;
        }
        self.version += 1;
        self.items
            .insert(path.to_owned(), item(path, text, self.version));
        Some(self.version)
    }

    fn pull(&self, since: u64) -> Vec<CloudItem> {
        self.items
            .values()
            .filter(|item| item.version > since)
            .cloned()
            .collect()
    }
}

#[derive(Default)]
struct Computer {
    files: BTreeMap<String, String>,
    state: CloudState,
}

impl Computer {
    fn sync(&mut self, cloud: &mut Cloud, answer: Option<CloudDecision>, network: Network) {
        let pulled = cloud.pull(self.state.pull_from(&|_| false));
        let local = self
            .files
            .iter()
            .map(|(path, text)| (path.clone(), digest(text)))
            .collect::<BTreeMap<_, _>>();
        let decisions = answer.map_or_else(BTreeMap::new, |answer| {
            local
                .keys()
                .chain(self.state.conflicts.keys())
                .map(|path| (path.clone(), answer))
                .collect()
        });
        let mut plan = plan_cloud(&CloudPlanInput {
            local: &local,
            unobserved: &|_| false,
            state: &self.state,
            pulled: &pulled,
            decisions: &decisions,
            policy: CloudPolicy::default(),
        });
        let mut sends = Vec::new();
        for (path, step) in &mut plan.steps {
            match *step {
                CloudStep::Download => {
                    self.files
                        .insert(path.clone(), plan.cloud[path].content.clone());
                }
                CloudStep::DeleteLocal => {
                    self.files.remove(path);
                }
                CloudStep::Upload { base_version } => {
                    sends.push((path.clone(), Some(self.files[path].clone()), base_version));
                }
                CloudStep::DeleteCloud { base_version } => {
                    sends.push((path.clone(), None, base_version));
                }
                CloudStep::Merge { .. } => {
                    *step = CloudStep::Conflict(CloudConflictKind::BothChanged);
                }
                _ => {}
            }
        }
        self.state = plan.next_state(&self.state);
        if network == Network::LostBeforeSend {
            return;
        }
        for (path, text, base_version) in sends {
            let accepted = cloud.push(&path, text.as_deref(), base_version);
            if let (Network::Good, Some(version)) = (network, accepted) {
                self.state
                    .record_upload(&path, version, text.as_deref().map(digest).as_deref());
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Network {
    Good,
    LostBeforeSend,
    /// The cloud stored the change but the answer never arrived.
    LostAnswer,
}

#[test]
fn one_editing_computer_never_conflicts_with_itself() {
    let mut cloud = Cloud::default();
    let (mut editor, mut reader) = (Computer::default(), Computer::default());
    for turn in 0..20 {
        for file in ["a", "b"] {
            if (turn + file.len()) % 5 == 0 {
                editor.files.remove(file);
            } else {
                editor
                    .files
                    .insert(file.to_owned(), format!("{file} {turn}"));
            }
        }
        let network = if turn % 3 == 0 {
            Network::LostBeforeSend
        } else {
            Network::Good
        };
        editor.sync(&mut cloud, None, network);
        reader.sync(&mut cloud, None, Network::Good);
        assert!(editor.state.conflicts.is_empty(), "turn {turn}");
        assert!(reader.state.conflicts.is_empty(), "turn {turn}");
    }
    editor.sync(&mut cloud, None, Network::Good);
    reader.sync(&mut cloud, None, Network::Good);
    assert_eq!(editor.files, reader.files);
}

#[test]
fn three_computers_agree_after_any_order_of_changes_and_lost_uploads() {
    for seed in 1_u64..=300 {
        let mut random = seed;
        let mut next = |bound: u64| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (random >> 33) % bound
        };
        let mut cloud = Cloud::default();
        let mut computers = [
            Computer::default(),
            Computer::default(),
            Computer::default(),
        ];
        for turn in 0..60 {
            let who = usize::try_from(next(3)).unwrap();
            let path = format!("p{}", next(6));
            match next(10) {
                0..=3 => {
                    computers[who].files.insert(path, format!("text {turn}"));
                }
                4 => {
                    computers[who].files.remove(&path);
                }
                5 => computers[who].state = CloudState::default(),
                6 => computers[who].sync(&mut cloud, None, Network::LostBeforeSend),
                7 => computers[who].sync(&mut cloud, None, Network::LostAnswer),
                _ => computers[who].sync(&mut cloud, None, Network::Good),
            }
        }
        // The user answers every open conflict; then nothing may be left to do.
        for _ in 0..6 {
            for computer in &mut computers {
                computer.sync(&mut cloud, Some(CloudDecision::UseCloud), Network::Good);
            }
        }
        let live = cloud
            .items
            .iter()
            .filter(|(_, item)| !item.deleted)
            .map(|(path, item)| (path.clone(), item.content.clone()))
            .collect::<BTreeMap<_, _>>();
        for computer in &computers {
            assert_eq!(computer.files, live, "seed {seed}");
            assert!(computer.state.conflicts.is_empty(), "seed {seed}");
        }
        let before = cloud.version;
        for computer in &mut computers {
            computer.sync(&mut cloud, None, Network::Good);
        }
        assert_eq!(cloud.version, before, "a settled sync sends nothing");
    }
}
