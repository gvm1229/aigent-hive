use super::super::cloud_apply::tests::knowledge_folder;
use super::*;
use crate::collection::{CollectionKind, CollectionState, CollectionVisibility};
use crate::rag::{
    plan_remember, ClaimKind, RememberDisposition, RememberRequest, RetrievalRequest,
    RetrievalScope,
};
use crate::store::{fail_after_canonical_writes, CollectionRegistration, RagStore};
use std::fs;
use tempfile::TempDir;

mod random_notes;

const NONE: [&str; 0] = [];
const NOW: &str = "2026-12-29T00:00:00Z";

/// One user folder with one project. Every computer numbers its project differently, as the
/// folder paths of two computers do.
struct Computer {
    root: TempDir,
    _project: TempDir,
    collection: String,
}

impl Computer {
    fn new(letter: char) -> Self {
        let (root, project) = (knowledge_folder(), knowledge_folder());
        let collection = format!("collection-{}", letter.to_string().repeat(64));
        let store = RagStore::open(root.path()).unwrap();
        store.ensure_registry().unwrap();
        store
            .register_collection(CollectionRegistration {
                collection_id: Some(collection.clone()),
                kind: CollectionKind::RegisteredProject,
                state: CollectionState::Attached,
                aliases: vec!["app".to_owned()],
                local_locator: Some(project.path().to_path_buf()),
                source_project_id: Some("app".to_owned()),
                default_visibility: CollectionVisibility::ProjectPrivate,
                portable_identity: None,
                reviewed_inventory_digest: None,
            })
            .unwrap();
        Self {
            root,
            _project: project,
            collection,
        }
    }

    fn linked(letter: char, cloud: &mut Shared) -> Self {
        let computer = Self::new(letter);
        computer.link(cloud);
        computer.sync(cloud);
        computer
    }

    fn link(&self, cloud: &Shared) {
        let name = format!("computer {}", self.collection.len());
        link_project(self.root.path(), &self.collection, "app", &name, cloud, NOW).unwrap();
    }

    fn store(&self) -> RagStore {
        RagStore::open(self.root.path()).unwrap()
    }

    fn claims(&self) -> Vec<CanonicalClaim> {
        self.store()
            .load_collection_claims(&self.collection)
            .unwrap()
    }

    fn request(&self, topic: &str, text: &str) -> RememberRequest {
        RememberRequest {
            collection_id: self.collection.clone(),
            claim_key: topic.to_owned(),
            claim_id: None,
            locator: format!("{CLAIMS_RELATIVE}/{}/new.md", self.collection),
            kind: ClaimKind::Decision,
            status: AssertionStatus::UserStated,
            visibility: RagVisibility::ProjectPrivate,
            normalized_fact: text.to_owned(),
            subject: None,
            provenance: ClaimProvenance {
                source_kind: RememberSourceKind::UserStatement,
                summary: "said in a test".to_owned(),
                locator: format!("request:{topic}"),
                digest: sha256_digest(text.as_bytes()),
            },
            sources: Vec::new(),
            supersedes: Vec::new(),
            expected_active_digest: None,
            observed_at: None,
            verified_at: None,
            lifetime: None,
        }
    }

    fn remember(&self, request: &RememberRequest) -> Result<(), WikiError> {
        let plan = plan_remember(&self.claims(), request, 1).unwrap();
        self.store()
            .apply_remember_plans_or_defer(std::slice::from_ref(&plan))?;
        if plan.disposition == RememberDisposition::Noop {
            say_again(self.root.path(), request)?;
        }
        Ok(())
    }

    fn say(&self, topic: &str, text: &str) {
        self.remember(&self.request(topic, text)).unwrap();
    }

    /// The new fact replaces the current one of its topic.
    fn change(&self, topic: &str, text: &str) {
        let mut request = self.request(topic, text);
        let old = self.active();
        let old = old.iter().filter(|claim| claim.claim_key == topic);
        request.supersedes = old.map(|claim| claim.claim_id.clone()).collect();
        self.remember(&request).unwrap();
    }

    fn forget(&self, text: &str) -> Result<(), WikiError> {
        self.edit(text, |claim| {
            claim.lifetime.get_or_insert_default().deprecated = Some(ClaimDeprecation {
                at: NOW.to_owned(),
                reason: "no longer true".to_owned(),
                replaced_by: None,
            });
        })
    }

    fn edit(&self, text: &str, change: impl Fn(&mut CanonicalClaim)) -> Result<(), WikiError> {
        let pairs = self
            .active()
            .into_iter()
            .filter(|claim| claim.normalized_fact == text)
            .map(|old| {
                let mut new = old.clone();
                change(&mut new);
                new.digest = claim_digest(&new);
                (old, new)
            })
            .collect::<Vec<_>>();
        assert!(!pairs.is_empty(), "{text}");
        self.store().replace_active_claims(&pairs).map(|_| ())
    }

    fn keep_here(&self, text: &str, kept: bool) -> Result<(), WikiError> {
        let ids = self.claims().into_iter();
        let ids = ids.filter(|claim| claim.normalized_fact == text);
        let ids = ids.map(|claim| claim.claim_id).collect();
        self.store().set_keep_here(&ids, kept).map(|_| ())
    }

    fn active(&self) -> Vec<CanonicalClaim> {
        let claims = self.claims().into_iter();
        claims.filter(|claim| !is_retired(claim)).collect()
    }

    /// The current texts of the project, in order.
    fn screen(&self) -> Vec<String> {
        let mut texts = self
            .active()
            .into_iter()
            .map(|claim| claim.normalized_fact)
            .collect::<Vec<_>>();
        texts.sort();
        texts
    }

    /// The texts a search of this project finds.
    fn finds(&self, query: &str) -> Vec<String> {
        let request = RetrievalRequest {
            scope: RetrievalScope::Auto,
            current_collection_id: Some(self.collection.clone()),
            query: query.to_owned(),
            query_expansions: Vec::new(),
            top_k: 5,
            byte_budget: 16_384,
            confidential_collection_id: None,
        };
        let found = self.store().retrieve(&request).unwrap();
        found.hits.into_iter().map(|hit| hit.text).collect()
    }

    fn receive(&self, cloud: &Shared) -> ProjectSync {
        sync_project_local(self.root.path(), &self.collection, cloud, NOW).unwrap()
    }

    fn sync(&self, cloud: &mut Shared) -> ProjectSync {
        let done = self.receive(cloud);
        cloud.merge(&done.send);
        cloud.drop_erased();
        confirm_sent(self.root.path(), &self.collection, &done.send).unwrap();
        done
    }

    fn state_files(&self) -> [PathBuf; 2] {
        [KEPT_FOLDER, COPY_FOLDER]
            .map(|folder| self.root.path().join(state_path(folder, &self.collection)))
    }

    fn state(&self) -> [Option<Vec<u8>>; 2] {
        self.state_files().map(|file| fs::read(file).ok())
    }

    fn claim_file(&self, text: &str) -> PathBuf {
        let claims = self.claims();
        let claim = claims.iter().find(|claim| claim.normalized_fact == text);
        self.root.path().join(&claim.unwrap().locator)
    }
}

fn sync_all(computers: &[&Computer], cloud: &mut Shared) {
    for _ in 0..2 {
        for computer in computers {
            computer.sync(cloud);
        }
    }
}

fn pair() -> (Computer, Computer, Shared) {
    let mut cloud = Shared::default();
    let pc = Computer::linked('a', &mut cloud);
    let mac = Computer::linked('b', &mut cloud);
    (pc, mac, cloud)
}

#[test]
fn two_folders_share_one_name() {
    let (pc, mac, mut cloud) = pair();
    pc.say("deploy.day", "deploy on friday");
    pc.say("logo.color", "the logo is green");
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["deploy on friday", "the logo is green"]);
    assert_eq!(
        mac.finds("friday"),
        ["deploy on friday"],
        "a search finds it"
    );

    mac.change("deploy.day", "deploy on monday");
    mac.forget("the logo is green").unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    for computer in [&pc, &mac] {
        assert_eq!(computer.screen(), ["deploy on monday"]);
        assert_eq!(computer.finds("friday"), NONE);
    }
    let quiet = pc.sync(&mut cloud);
    assert_eq!(quiet, ProjectSync::default(), "nothing goes back and forth");
    let rows = cloud
        .columns
        .values()
        .map(BTreeMap::len)
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter().sum::<usize>(),
        2 + 3,
        "received facts do not go up again"
    );
}

#[test]
fn an_unshared_project_leaves_no_trace() {
    let computer = Computer::new('a');
    computer.say("deploy.day", "deploy on friday");
    computer.say("deploy.day", "deploy on friday");
    computer.change("deploy.day", "deploy on monday");
    computer.keep_here("deploy on monday", true).unwrap();
    computer.forget("deploy on monday").unwrap();
    for folder in [KEPT_FOLDER, COPY_FOLDER] {
        assert!(!computer.root.path().join(folder).exists(), "{folder}");
    }
    let refused = sync_project_local(
        computer.root.path(),
        &computer.collection,
        &Shared::default(),
        NOW,
    );
    assert!(refused.is_err());
}

/// Sharing waits for the maintainer's approval: no command may start it, so no project gets a
/// state file, a row or a request.
#[test]
fn no_command_starts_sharing() {
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("..")];
    let mut callers = BTreeSet::new();
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "rs") {
                files += 1;
                let source = fs::read_to_string(&path).unwrap();
                let calls = ["link_project", "sync_project_local", "confirm_sent"];
                if calls.iter().any(|call| source.contains(call)) {
                    let path = path.to_string_lossy().replace('\\', "/");
                    callers.insert(
                        path.rsplit_once("/crates/hive-wiki/../")
                            .unwrap()
                            .1
                            .to_owned(),
                    );
                }
            }
        }
    }
    assert!(
        files > 300,
        "the source of the product was not found: {files}"
    );
    let own = [
        "hive-cli/tests/shared_project_state.rs",
        "hive-wiki/src/bundle_store/project_apply.rs",
        "hive-wiki/src/bundle_store/project_apply/tests.rs",
    ];
    assert_eq!(callers, own.map(str::to_owned).into());
}

#[test]
fn every_command_records_what_it_said() {
    let (pc, mac, mut cloud) = pair();
    let all = [&pc, &mac];
    // Values beside the text, at the first word and later.
    let mut request = pc.request("a.date", "dated");
    request.subject = Some("release".to_owned());
    request.lifetime = Some(ClaimLifetime {
        expires_at: Some("2027-01-31".to_owned()),
        ..ClaimLifetime::default()
    });
    pc.remember(&request).unwrap();
    sync_all(&all, &mut cloud);
    let seen = &mac.active()[0];
    assert_eq!(seen.subject.as_deref(), Some("release"));
    let expires = |computer: &Computer| {
        let claim = &computer.active()[0];
        let lifetime = claim.lifetime.clone().unwrap_or_default();
        (lifetime.expires_at, lifetime.pinned)
    };
    assert_eq!(expires(&mac), (Some("2027-01-31".to_owned()), false));
    mac.edit("dated", |claim| {
        let lifetime = claim.lifetime.get_or_insert_default();
        lifetime.expires_at = None;
        lifetime.pinned = true;
    })
    .unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(expires(&pc), (None, true));

    // An instruction that ended is deleted, not marked.
    let mut request = pc.request("a.ended", "over");
    request.lifetime = Some(ClaimLifetime {
        expires_at: Some("2026-12-01".to_owned()),
        ..ClaimLifetime::default()
    });
    pc.remember(&request).unwrap();
    sync_all(&all, &mut cloud);
    assert_eq!(mac.screen(), ["dated", "over"]);
    let over = pc.active();
    let over = over.iter().filter(|claim| claim.normalized_fact == "over");
    let over = over.cloned().collect::<Vec<_>>();
    pc.store().delete_ended_claims(&over).unwrap();
    sync_all(&all, &mut cloud);
    assert_eq!(mac.screen(), ["dated"]);
    assert_eq!(pc.screen(), ["dated"], "a deleted file does not come back");
}

#[test]
fn saying_it_again_makes_it_mine_too() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    mac.say("a.x", "shared words");
    sync_all(&[&mac, &pc], &mut cloud);
    let rows = |cloud: &Shared| cloud.columns.values().map(BTreeMap::len).sum::<usize>();
    assert_eq!(rows(&cloud), 2);
    assert_eq!(mac.screen(), ["shared words"]);
}

#[test]
fn the_first_connection_brings_what_is_current() {
    let mut cloud = Shared::default();
    let (pc, mac) = (Computer::new('a'), Computer::new('b'));
    pc.say("a.x", "both had it");
    pc.say("a.pc", "only on the pc");
    mac.say("a.x", "both had it");
    mac.say("a.old", "forgotten before");
    mac.forget("forgotten before").unwrap();
    mac.say("a.own", "stays here");
    mac.keep_here("stays here", true).unwrap();
    for computer in [&pc, &mac] {
        computer.link(&cloud);
        computer.sync(&mut cloud);
    }
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["both had it", "only on the pc"]);
    assert_eq!(
        mac.screen(),
        ["both had it", "only on the pc", "stays here"]
    );
    let sent = serde_json::to_string(&cloud).unwrap();
    assert!(!sent.contains("forgotten before") && !sent.contains("stays here"));
}

#[test]
fn what_cannot_be_sent_stays_visible_and_leaves_no_trace() {
    let (pc, mac, mut cloud) = pair();
    pc.say("deploy.day", "deploy on friday");
    sync_all(&[&pc, &mac], &mut cloud);
    let folder = pc.root.path().join("notes").display().to_string();
    let mut secret = pc.request("deploy.day", "deploy on monday, but tell nobody");
    secret.visibility = RagVisibility::Confidential;
    secret.supersedes = vec![pc.active()[0].claim_id.clone()];
    pc.remember(&secret).unwrap();
    let path = format!("the notes are in {folder}");
    pc.say("notes.place", &path);
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["deploy on monday, but tell nobody", &path]);
    assert_eq!(
        mac.screen(),
        ["deploy on friday"],
        "its answer is still current"
    );
    let sent = serde_json::to_string(&cloud).unwrap();
    for text in ["deploy on monday, but tell nobody", path.as_str()] {
        let topic = if text == path {
            "notes.place"
        } else {
            "deploy.day"
        };
        let id = crate::project_columns::fact_id(topic, text);
        assert!(!sent.contains(&id) && !sent.contains("tell nobody"));
    }
}

#[test]
fn a_mark_can_be_taken_away_but_not_put_on_shared_knowledge() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "first here");
    pc.keep_here("first here", true).unwrap_err();
    let mut request = pc.request("a.y", "kept");
    request.lifetime = Some(ClaimLifetime {
        keep_here: true,
        ..ClaimLifetime::default()
    });
    pc.remember(&request).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["first here"]);
    let before = pc.state();
    let refused = pc.keep_here("first here", true).unwrap_err().to_string();
    assert!(
        refused.contains("another computer may already have"),
        "{refused}"
    );
    assert_eq!(pc.state(), before);
    assert_eq!(pc.screen(), ["first here", "kept"]);
    pc.keep_here("kept", false).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["first here", "kept"]);
}

#[test]
fn a_missing_or_unknown_file_says_nothing() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    fs::remove_file(mac.claim_file("shared words")).unwrap();
    mac.store().rebuild().unwrap();
    assert_eq!(mac.screen(), NONE);
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(mac.screen(), ["shared words"], "it is received again");
    assert_eq!(pc.screen(), ["shared words"]);

    // A file from elsewhere, such as an old backup copied by hand.
    let mut foreign = pc.active().remove(0);
    foreign.normalized_fact = "from a backup".to_owned();
    foreign.claim_key = "a.backup".to_owned();
    foreign.claim_id = claim_id(&pc.collection, "backup");
    foreign.locator = format!(
        "{CLAIMS_RELATIVE}/{}/{}.md",
        pc.collection, foreign.claim_id
    );
    foreign.digest = claim_digest(&foreign);
    let text = render_claim_markdown(&foreign).unwrap();
    fs::write(pc.root.path().join(&foreign.locator), text).unwrap();
    pc.store().rebuild().unwrap();
    // A command about something else does not speak for it.
    pc.say("a.z", "said meanwhile");
    assert_eq!(pc.sync(&mut cloud).unknown_files, 1);
    pc.forget("said meanwhile").unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["from a backup", "shared words"]);
    assert_eq!(mac.screen(), ["shared words"]);
}

#[test]
fn without_a_copy_a_command_changes_nothing_until_one_connection() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    let [_, copy] = pc.state_files();
    fs::remove_file(&copy).unwrap();
    let before = pc.state();
    let request = pc.request("a.y", "said offline");
    let refused = pc.remember(&request).unwrap_err().to_string();
    assert!(refused.contains("connect once first"), "{refused}");
    pc.forget("shared words").unwrap_err();
    assert_eq!(pc.state(), before);
    assert_eq!(pc.screen(), ["shared words"]);
    // Other knowledge is not held up.
    let mut global = request.clone();
    global.collection_id = USER_ROOT_COLLECTION_ID.to_owned();
    pc.remember(&global).unwrap();
    assert!(pc.sync(&mut cloud).new_column);
    pc.remember(&request).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["said offline", "shared words"]);
    // A damaged copy is received again too.
    fs::write(&copy, "{").unwrap();
    assert!(pc.sync(&mut cloud).new_column);
    assert_eq!(pc.screen(), ["said offline", "shared words"]);
}

#[test]
fn a_damaged_state_stops_before_anything_is_lost() {
    let (pc, _mac, cloud) = pair();
    pc.say("a.x", "shared words");
    let [kept, _] = pc.state_files();
    let good = fs::read(&kept).unwrap();
    fs::write(&kept, "{").unwrap();
    let request = pc.request("a.y", "another");
    let refused = pc.remember(&request).unwrap_err().to_string();
    assert!(refused.contains("damaged"), "{refused}");
    sync_project_local(pc.root.path(), &pc.collection, &cloud, NOW).unwrap_err();
    assert_eq!(fs::read(&kept).unwrap(), b"{");
    let mut later = serde_json::from_slice::<Value>(&good).unwrap();
    later["schema_version"] = 2.into();
    fs::write(&kept, later.to_string()).unwrap();
    let refused = pc.remember(&request).unwrap_err().to_string();
    assert!(refused.contains("update Hive first"), "{refused}");
    assert_eq!(pc.screen(), ["shared words"]);
}

#[test]
fn a_failed_command_leaves_knowledge_and_state_as_they_were() {
    let (pc, _mac, _cloud) = pair();
    pc.say("a.x", "shared words");
    let before = (pc.state(), pc.claims());
    fail_after_canonical_writes();
    pc.remember(&pc.request("a.y", "never said")).unwrap_err();
    assert_eq!((pc.state(), pc.claims()), before);
    pc.say("a.y", "said later");
    assert_eq!(pc.screen(), ["said later", "shared words"]);
    assert_ne!(pc.state(), before.0);
}

#[test]
fn an_answer_that_never_came_changes_nothing() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    // The cloud took it, but this computer never heard so.
    let done = pc.receive(&cloud);
    cloud.merge(&done.send);
    mac.sync(&mut cloud);
    mac.forget("shared words").unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!([pc.screen(), mac.screen()], [NONE; 2]);
}

#[test]
fn a_forgotten_fact_that_is_taken_back_is_one_file() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    mac.forget("shared words").unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), NONE);
    let old = pc.claims().remove(0);
    let mut again = old.clone();
    again.lifetime = None;
    again.digest = claim_digest(&again);
    let pairs = [(old, again)];
    pc.store().replace_active_claims(&pairs).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["shared words"]);
    assert_eq!(mac.screen(), ["shared words"]);
    assert_eq!(mac.claims().len(), 1, "the ended claim came back");
}

/// The files of the user folder that a command changed, in the order it writes them.
fn changes(root: &Path, before: &BTreeMap<PathBuf, Vec<u8>>) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let after = files(root);
    let paths = before.keys().chain(after.keys()).collect::<BTreeSet<_>>();
    let changed = paths
        .into_iter()
        .filter(|path| before.get(*path) != after.get(*path));
    changed
        .map(|path| (path.clone(), after.get(path).cloned()))
        .collect()
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for folder in [KEPT_FOLDER, CLAIMS_RELATIVE, COPY_FOLDER] {
        let mut folders = vec![root.join(folder)];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let bytes = fs::read(&path).unwrap();
                    found.insert(path, bytes);
                }
            }
        }
    }
    found
}

/// Put `after` back to what it was, except for the first `landed` changes.
fn killed(before: &BTreeMap<PathBuf, Vec<u8>>, all: &[(PathBuf, Option<Vec<u8>>)], landed: usize) {
    for (index, (path, new)) in all.iter().enumerate() {
        let old = before.get(path);
        match if index < landed { new.as_ref() } else { old } {
            Some(bytes) => fs::write(path, bytes).unwrap(),
            None => drop(fs::remove_file(path)),
        }
    }
}

type Command = (&'static str, fn(&Computer), [&'static [&'static str]; 2]);

#[test]
fn a_command_killed_between_two_files_is_done_or_not_done() {
    let commands: [Command; 3] = [
        (
            "say",
            |pc| pc.say("a.y", "new words"),
            [&["shared words"], &["new words", "shared words"]],
        ),
        (
            "forget",
            |pc| pc.forget("shared words").unwrap(),
            [&["shared words"], &[]],
        ),
        (
            "keep",
            |pc| {
                let mut request = pc.request("a.z", "only here");
                request.visibility = RagVisibility::Confidential;
                pc.remember(&request).unwrap();
            },
            [&["shared words"], &["only here", "shared words"]],
        ),
    ];
    for (name, command, screens) in commands {
        for landed in 0..=3 {
            let (pc, mac, mut cloud) = pair();
            pc.say("a.x", "shared words");
            sync_all(&[&pc, &mac], &mut cloud);
            let before = files(pc.root.path());
            command(&pc);
            let all = changes(pc.root.path(), &before);
            // A private fact is not in the copy.
            assert!(all.len() >= 2 && all.len() <= 3, "{name}: {}", all.len());
            killed(&before, &all, landed.min(all.len()));
            pc.store().rebuild().unwrap();
            sync_all(&[&pc, &mac], &mut cloud);
            let screen = pc.screen();
            assert!(
                screens.contains(
                    &screen
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .as_slice()
                ),
                "{name} {landed}: {screen:?}"
            );
            let others = screen.iter().filter(|text| *text != "only here");
            assert_eq!(
                mac.screen(),
                others.cloned().collect::<Vec<_>>(),
                "{name} {landed}"
            );
            assert!(!serde_json::to_string(&cloud).unwrap().contains("only here"));
        }
    }
}

#[test]
fn the_journal_of_an_interrupted_command_names_only_knowledge() {
    let (pc, _mac, _cloud) = pair();
    let store = pc.store();
    // The journal of a write that waits for its index is the one a killed command leaves.
    let index = pc.root.path().join(crate::shared::SHARED_INDEX_RELATIVE);
    let held = hold(&index);
    let plan = plan_remember(&pc.claims(), &pc.request("a.x", "said meanwhile"), 1).unwrap();
    let pending = store.apply_remember_plans_or_defer(&[plan]).unwrap().1;
    drop(held);
    if cfg!(windows) {
        assert!(pending.is_some());
        let journal = fs::read_to_string(pc.root.path().join(crate::store::RAG_DIRTY_RELATIVE));
        assert!(!journal.unwrap().contains("cloud-projects"));
    }
    pc.store().ensure_index_ready().unwrap();
    assert_eq!(pc.finds("meanwhile"), ["said meanwhile"]);
    let state = serde_json::from_slice::<Kept>(&pc.state()[0].clone().unwrap()).unwrap();
    assert!(serde_json::to_string(&state)
        .unwrap()
        .contains("said meanwhile"));
}

/// Holds one file the way a program without sharing does. Unix has no such lock.
fn hold(path: &Path) -> fs::File {
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    options.open(path).unwrap()
}

#[test]
fn an_import_is_not_a_command() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "forgotten later");
    pc.say("a.y", "stays");
    sync_all(&[&pc, &mac], &mut cloud);
    let folder = knowledge_folder();
    let (old, foreign) = (
        folder.path().join("old.hivekb"),
        folder.path().join("new.hivekb"),
    );
    let export = |computer: &Computer, file: &Path| {
        crate::bundle_store::export_bundle(
            computer.root.path(),
            crate::bundle_store::BundleScope::Project {
                id: "app".to_owned(),
            },
            file,
            &crate::bundle_io::BundlePublishMode::CreateOnly,
            crate::portable::BundleLimits::default(),
        )
        .unwrap();
    };
    let import = |computer: &Computer, file: &Path| {
        crate::bundle_store::import_bundle(
            computer.root.path(),
            file,
            crate::bundle_store::BundleImportMode::Apply,
            crate::portable::BundleLimits::default(),
        )
    };
    export(&pc, &old);
    // The same project numbered alike, on a computer that was never connected.
    let other = Computer::new('a');
    other.say("a.new", "from the other folder");
    export(&other, &foreign);

    pc.forget("forgotten later").unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    for claim in pc.claims() {
        if claim.normalized_fact == "forgotten later" {
            fs::remove_file(pc.root.path().join(&claim.locator)).unwrap();
        }
    }
    pc.store().rebuild().unwrap();
    import(&pc, &old).unwrap();
    import(&pc, &foreign).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    for computer in [&pc, &mac] {
        assert_eq!(computer.screen(), ["from the other folder", "stays"]);
    }
    let rows = cloud.columns.values().flat_map(BTreeMap::values);
    let imported = rows
        .filter_map(|row| Some(row.latest()?.1))
        .filter(|said| said.before);
    assert_eq!(imported.count(), 1);

    // Without the copy an import is refused like a command.
    let [_, copy] = pc.state_files();
    fs::remove_file(copy).unwrap();
    let third = Computer::new('a');
    third.say("a.third", "offline import");
    let file = folder.path().join("third.hivekb");
    export(&third, &file);
    let before = (pc.state(), pc.claims());
    let refused = import(&pc, &file).unwrap_err().to_string();
    assert!(refused.contains("connect once first"), "{refused}");
    assert_eq!((pc.state(), pc.claims()), before);
}

/// The only statement of a row.
fn one(row: &mut Row) -> &mut crate::project_columns::Statement {
    row.statements.values_mut().next().unwrap()
}

#[test]
fn damaged_rows_stay_out() {
    let (pc, mac, mut cloud) = pair();
    for (topic, text) in [
        ("a.a", "sound"),
        ("a.b", "bent"),
        ("a.c", "future"),
        ("a.d", "valued"),
    ] {
        pc.say(topic, text);
    }
    pc.sync(&mut cloud);
    let mut bent = cloud.clone();
    let named = |topic: &str, text: &str| fact_id(topic, text);
    for rows in bent.columns.values_mut() {
        let row = |id: String, rows: &mut BTreeMap<String, Row>| rows.remove(&id).unwrap();
        let mut other_words = row(named("a.b", "bent"), rows);
        one(&mut other_words).fact.text = "something else".to_owned();
        rows.insert(named("a.b", "bent"), other_words);
        rows.get_mut(&named("a.c", "future"))
            .unwrap()
            .schema_version += 1;
        let valued = rows.get_mut(&named("a.d", "valued")).unwrap();
        valued.labels.insert(
            "expires_at".to_owned(),
            crate::project_columns::Values {
                set: BTreeMap::from([("1".to_owned(), "never".into())]),
                saw: BTreeSet::new(),
            },
        );
        let mut secret = rows[&named("a.a", "sound")].clone();
        let token = format!("the token is ghp_{}", "a1B2".repeat(9));
        let said = &mut one(&mut secret).fact;
        said.text.clone_from(&token);
        secret.text = text_id(&token);
        rows.insert(named("a.a", &token), secret);
    }
    let done = mac.receive(&bent);
    assert_eq!(
        (mac.screen(), done.damaged_rows),
        (vec!["sound".to_owned()], 4)
    );
    assert_eq!(
        done.send,
        Shared::default(),
        "nothing of a later Hive is replaced"
    );
    mac.sync(&mut cloud);
    assert_eq!(mac.screen(), ["bent", "future", "sound", "valued"]);
}

#[test]
fn a_copied_user_folder_goes_on_in_its_own_column() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    let old = files(pc.root.path());
    pc.say("a.y", "said after the copy");
    pc.sync(&mut cloud);
    let own = |state: &[Option<Vec<u8>>; 2]| {
        let kept = serde_json::from_slice::<Value>(state[0].as_ref().unwrap()).unwrap();
        kept["own"].as_str().unwrap().to_owned()
    };
    let first = own(&pc.state());
    // The copied folder knows less than the cloud has from its own column.
    let new = changes(pc.root.path(), &old);
    killed(&old, &new, 0);
    pc.store().rebuild().unwrap();
    assert!(pc.sync(&mut cloud).new_column);
    assert_ne!(own(&pc.state()), first);
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["said after the copy", "shared words"]);
    assert_eq!(mac.screen(), pc.screen());
}

#[test]
fn scanned_and_moved_facts_arrive() {
    use crate::scan::{ClaimEvidence, ClaimEvidenceKind, ReviewedClaim, ValidatedClaims};
    let (pc, mac, mut cloud) = pair();
    let scanned = |statement: &str, applicability: Option<&str>| ValidatedClaims {
        inventory_digest: sha256_digest(statement.as_bytes()),
        collection_claims: vec![ReviewedClaim {
            schema_version: crate::scan::SCAN_SCHEMA_VERSION,
            claim_id: "purpose".to_owned(),
            kind: crate::scan::ClaimKind::ProjectProfile,
            statement: statement.to_owned(),
            version: None,
            revision: None,
            applicability: applicability.map(str::to_owned),
            evidence: vec![ClaimEvidence {
                locator: "README.md".to_owned(),
                content_digest: sha256_digest(b"evidence"),
                kind: ClaimEvidenceKind::Document,
            }],
            agent_reviewed: true,
            global_promotion_candidate: false,
        }],
        promotion_candidates: Vec::new(),
    };
    let scan = |statement: &str, applicability: Option<&str>| {
        let store = pc.store();
        store
            .apply_reviewed_claims(&pc.collection, &scanned(statement, applicability))
            .unwrap();
    };
    scan("the project draws maps", None);
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["the project draws maps"]);
    let evidence = |computer: &Computer| computer.active()[0].scan_metadata.clone();
    assert!(evidence(&mac).is_some());
    assert_eq!(evidence(&mac), evidence(&pc));
    // A note that names a folder of this computer stays here.
    let note = format!("only in {SHOP}/maps");
    move_project(&pc, SHOP);
    scan("the project draws maps", Some(&note));
    sync_all(&[&pc, &mac], &mut cloud);
    let applies = |computer: &Computer| evidence(computer).unwrap().applicability;
    assert_eq!([applies(&pc), applies(&mac)], [Some(note), None]);
    assert!(!serde_json::to_string(&cloud).unwrap().contains(SHOP));
    scan("the project prints maps", None);
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["the project prints maps"]);
    assert_eq!(pc.screen(), mac.screen());

    // Moved to the knowledge of all projects, and back.
    mac.say("a.moved", "true everywhere");
    sync_all(&[&mac, &pc], &mut cloud);
    let mut plan = mac.request("a.moved", "true everywhere");
    plan.collection_id = USER_ROOT_COLLECTION_ID.to_owned();
    plan.visibility = RagVisibility::Shared;
    let plan = plan_remember(&mac.claims(), &plan, 1).unwrap();
    let old = mac.active().into_iter();
    let old = old.filter(|claim| claim.claim_key == "a.moved");
    let old = old.collect::<Vec<_>>().remove(0);
    let mut gone = old.clone();
    gone.lifetime.get_or_insert_default().deprecated = Some(ClaimDeprecation {
        at: NOW.to_owned(),
        reason: "moved".to_owned(),
        replaced_by: plan.new_claim.as_ref().map(|claim| claim.claim_id.clone()),
    });
    gone.digest = claim_digest(&gone);
    mac.store()
        .rehome_claims(std::slice::from_ref(&plan), &[(old.clone(), gone.clone())])
        .unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), ["the project prints maps"]);
    mac.store()
        .restore_rehomed_claims(&[(gone, old)], &[plan.new_claim.unwrap()])
        .unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), ["the project prints maps", "true everywhere"]);
}

#[test]
fn a_likely_secret_is_private_even_when_a_file_brings_it() {
    let pc = Computer::new('a');
    pc.say("a.x", "plain words");
    let root = pin_absolute_directory(pc.root.path(), "user root").unwrap();
    let registry = load_registry(pc.root.path(), &root).unwrap().registry;
    let privacy = Privacy::new(pc.root.path(), &registry);
    let mut claim = pc.active().remove(0);
    assert_eq!(privacy.hold(&claim).unwrap(), Hold::Open);
    claim.normalized_fact = format!("the token is ghp_{}", "a1B2".repeat(9));
    assert_eq!(privacy.hold(&claim).unwrap(), Hold::Content);
}

#[test]
fn a_row_of_a_later_hive_is_not_replaced_by_its_older_copy() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    for row in cloud.columns.values_mut().flat_map(BTreeMap::values_mut) {
        row.schema_version += 1;
        row.ended
            .insert("later".to_owned(), BTreeSet::from(["1".to_owned()]));
    }
    let done = mac.receive(&cloud);
    assert_eq!((done.damaged_rows, done.send), (1, Shared::default()));
    assert_eq!(mac.screen(), ["shared words"]);
}

#[test]
fn what_leaves_the_project_leaves_the_folder() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "from the pc");
    mac.say("a.y", "from the mac");
    sync_all(&[&pc, &mac], &mut cloud);
    let own = |computer: &Computer| {
        let kept = computer.state()[0].clone().unwrap();
        let kept = serde_json::from_slice::<Value>(&kept).unwrap();
        kept["own"].as_str().unwrap().to_owned()
    };
    // The PC gave its project another name.
    let heading = cloud.headings.get_mut(&own(&pc)).unwrap();
    heading.n += 1;
    let before = std::mem::replace(&mut heading.id, "1".to_owned());
    heading.saw.insert(before);
    heading.name = "elsewhere".to_owned();
    mac.receive(&cloud);
    assert_eq!(mac.screen(), ["from the mac"]);
    assert_eq!(mac.claims().len(), 1);
}

#[test]
fn a_fact_said_back_elsewhere_reuses_the_ended_file() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    let first = pc.active().remove(0).claim_id;
    mac.forget("shared words").unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), NONE);
    let old = mac.claims().remove(0);
    let mut again = old.clone();
    again.lifetime = None;
    again.digest = claim_digest(&again);
    mac.store().replace_active_claims(&[(old, again)]).unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), ["shared words"]);
    let claims = pc.claims();
    assert_eq!((claims.len(), &claims[0].claim_id), (1, &first));
}

#[test]
fn what_arrived_no_longer_waits() {
    let (pc, _mac, mut cloud) = pair();
    let waiting = || {
        let kept = pc.state()[0].clone().unwrap();
        let kept = serde_json::from_slice::<Value>(&kept).unwrap();
        kept["unsent"].as_object().unwrap().len()
    };
    pc.say("a.x", "shared words");
    assert_eq!(waiting(), 1);
    pc.sync(&mut cloud);
    assert_eq!(waiting(), 0);
}

/// Say that the project of `computer` is in `folder`, without needing that folder.
fn move_project(computer: &Computer, folder: &str) {
    let file = computer.root.path().join(".hive/config/collections.yml");
    let text = fs::read_to_string(&file).unwrap();
    let own = computer.root.path().file_name().unwrap().to_str().unwrap();
    let mut moved = String::new();
    for line in text.lines() {
        match line.split_once("local_locator:") {
            Some((start, old)) if !old.contains(own) => {
                moved.extend([start, "local_locator: '", folder, "'\n"]);
            }
            _ => moved.extend([line, "\n"]),
        }
    }
    assert_ne!(moved, text);
    fs::write(file, moved).unwrap();
}

/// A folder that nothing but the project list makes private.
const SHOP: &str = if cfg!(windows) {
    "C:/ProgramData/shop"
} else {
    "/opt/shop"
};

#[test]
fn a_fact_that_is_private_only_here_holds_up_nothing_else() {
    // Forgotten here with a mark before the first connection, then said by another computer.
    for confidential in [false, true] {
        let mut cloud = Shared::default();
        let pc = Computer::new('a');
        let mut request = pc.request("a.x", "shared words");
        if confidential {
            request.visibility = RagVisibility::Confidential;
        } else {
            request.lifetime = Some(ClaimLifetime {
                keep_here: true,
                ..ClaimLifetime::default()
            });
        }
        pc.remember(&request).unwrap();
        pc.forget("shared words").unwrap();
        pc.link(&cloud);
        let mac = Computer::linked('b', &mut cloud);
        mac.say("a.x", "shared words");
        sync_all(&[&mac, &pc], &mut cloud);
        assert_eq!(pc.screen(), ["shared words"]);
        assert!(!is_kept_here(&pc.active()[0]));
        assert_eq!(pc.active()[0].visibility, RagVisibility::ProjectPrivate);
        pc.say("a.y", "something else");
        sync_all(&[&pc, &mac], &mut cloud);
        assert_eq!(mac.screen(), ["shared words", "something else"]);
    }
    // The words of another computer name a folder of this one.
    let (pc, mac, mut cloud) = pair();
    let text = format!("the shop is in {SHOP}");
    pc.say("a.x", &text);
    sync_all(&[&pc, &mac], &mut cloud);
    move_project(&mac, SHOP);
    mac.say("a.y", "something else");
    mac.edit(&text, |claim| claim.subject = Some("shop".to_owned()))
        .unwrap();
    // Saying the same words tells nobody anything new, so it is no refusal.
    mac.forget(&text).unwrap();
    mac.say("a.x", &text);
    let alias = |claim: &mut CanonicalClaim| {
        let lifetime = claim.lifetime.get_or_insert_default();
        lifetime.aliases = vec![format!("{SHOP}/secret")];
    };
    let refused = mac.edit(&text, alias).unwrap_err().to_string();
    assert!(
        refused.contains("another computer may already have"),
        "{refused}"
    );
    mac.forget(&text).unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), ["something else"]);
    assert!(!serde_json::to_string(&cloud).unwrap().contains("/secret"));
}

#[test]
fn a_moved_folder_sends_nothing_private() {
    let (pc, mac, mut cloud) = pair();
    move_project(&pc, SHOP);
    let text = format!("the shop is in {SHOP}");
    pc.say("a.x", &text);
    move_project(&pc, &format!("{SHOP}-new"));
    pc.say("a.y", "something else");
    pc.edit(&text, |claim| claim.subject = Some("shop".to_owned()))
        .unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["something else"]);
    assert_eq!(pc.screen(), ["something else", &text]);
}

#[test]
fn a_file_no_command_wrote_can_replace_a_shared_fact() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    let mut foreign = pc.active().remove(0);
    foreign.normalized_fact = "from a backup".to_owned();
    foreign.claim_id = claim_id(&pc.collection, "backup");
    foreign.locator = format!(
        "{CLAIMS_RELATIVE}/{}/{}.md",
        pc.collection, foreign.claim_id
    );
    foreign.digest = claim_digest(&foreign);
    let text = render_claim_markdown(&foreign).unwrap();
    fs::write(pc.root.path().join(&foreign.locator), text).unwrap();
    pc.store().rebuild().unwrap();
    pc.edit("shared words", |claim| {
        claim.lifetime.get_or_insert_default().deprecated = Some(ClaimDeprecation {
            at: NOW.to_owned(),
            reason: "the same".to_owned(),
            replaced_by: Some(foreign.claim_id.clone()),
        });
    })
    .unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    for computer in [&pc, &mac] {
        assert_eq!(computer.screen(), ["from a backup"]);
    }
}

#[test]
fn saying_what_another_computer_forgot_brings_it_back() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    mac.forget("shared words").unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!(pc.screen(), NONE);
    // The strict request sees a claim with these words and plans no change.
    pc.say("a.x", "shared words");
    assert_eq!(pc.screen(), ["shared words"]);
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(mac.screen(), ["shared words"]);
}

#[test]
fn every_computer_shows_the_same_kind() {
    let mut cloud = Shared::default();
    let (pc, mac) = (Computer::new('a'), Computer::new('b'));
    pc.say("a.x", "shared words");
    let mut other = mac.request("a.x", "shared words");
    other.kind = ClaimKind::Workflow;
    other.status = AssertionStatus::Observed;
    mac.remember(&other).unwrap();
    for computer in [&pc, &mac] {
        computer.link(&cloud);
        computer.sync(&mut cloud);
    }
    let all = [&pc, &mac];
    sync_all(&all, &mut cloud);
    let kinds = || all.map(|computer| (computer.active()[0].kind, computer.active()[0].status));
    assert_eq!(kinds()[0], kinds()[1]);
    // A kind set by a command wins on every computer.
    for kind in [ClaimKind::Convention, ClaimKind::Decision] {
        let mut request = pc.request("a.x", "shared words");
        request.kind = kind;
        request.supersedes = vec![pc.active()[0].claim_id.clone()];
        pc.remember(&request).unwrap();
        assert_eq!(pc.active()[0].kind, kind);
        sync_all(&all, &mut cloud);
        assert_eq!(kinds().map(|(kind, _)| kind), [kind; 2]);
    }
}

#[test]
fn an_ended_claim_names_the_file_that_is_here() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "deploy on friday");
    pc.say("a.y", "friday is deploy day");
    sync_all(&[&pc, &mac], &mut cloud);
    let kept = mac.active().into_iter();
    let kept = kept.filter(|claim| claim.claim_key == "a.x");
    let kept = kept.collect::<Vec<_>>().remove(0).claim_id;
    mac.edit("friday is deploy day", |claim| {
        claim.lifetime.get_or_insert_default().deprecated = Some(ClaimDeprecation {
            at: NOW.to_owned(),
            reason: "the same".to_owned(),
            replaced_by: Some(kept.clone()),
        });
    })
    .unwrap();
    sync_all(&[&mac, &pc], &mut cloud);
    let claims = pc.claims();
    let ended = claims.iter().find(|claim| is_retired(claim)).unwrap();
    let ended = ended.lifetime.as_ref().unwrap().deprecated.as_ref();
    let by = ended.unwrap().replaced_by.as_ref().unwrap();
    assert!(claims.iter().any(|claim| claim.claim_id == *by));
}

#[test]
fn a_state_alone_needs_no_journal() {
    let (pc, _mac, _cloud) = pair();
    pc.say("a.x", "shared words");
    let journal = pc.root.path().join(crate::store::RAG_DIRTY_RELATIVE);
    // Another command still waits for the index: saying a known fact again works all the same.
    fs::write(&journal, "{}").unwrap();
    let before = pc.state();
    say_again(pc.root.path(), &pc.request("a.x", "shared words")).unwrap();
    assert_ne!(pc.state(), before);
    assert_eq!(fs::read_to_string(&journal).unwrap(), "{}");
}

#[test]
fn a_sync_killed_between_two_files_is_finished_by_the_next() {
    let commands: [fn(&Computer); 3] = [
        |mac| mac.say("a.y", "new words"),
        |mac| mac.forget("shared words").unwrap(),
        |mac| mac.change("a.x", "other words"),
    ];
    for command in commands {
        for landed in 0..=5 {
            let (pc, mac, mut cloud) = pair();
            pc.say("a.x", "shared words");
            sync_all(&[&pc, &mac], &mut cloud);
            command(&mac);
            mac.sync(&mut cloud);
            let before = files(pc.root.path());
            pc.receive(&cloud);
            let all = changes(pc.root.path(), &before);
            killed(&before, &all, landed.min(all.len()));
            pc.store().rebuild().unwrap();
            sync_all(&[&pc, &mac], &mut cloud);
            assert_eq!(pc.screen(), mac.screen(), "{landed}");
            assert_eq!(pc.sync(&mut cloud).unknown_files, 0);
        }
    }
}

#[test]
fn the_cloud_cannot_bring_confidential_rows_or_bent_names() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    pc.sync(&mut cloud);
    let mut bent = cloud.clone();
    for row in bent.columns.values_mut().flat_map(BTreeMap::values_mut) {
        let said = &mut one(row).fact;
        said.visibility = RagVisibility::Confidential;
    }
    let done = mac.receive(&bent);
    assert_eq!((mac.screen().len(), done.damaged_rows), (0, 1));
    for name in ["app\n", " ", ""] {
        let mut bent = cloud.clone();
        for heading in bent.headings.values_mut() {
            heading.n += 1;
            heading.name = name.to_owned();
        }
        let done = mac.receive(&bent);
        assert_eq!(done.damaged_rows, bent.headings.len(), "{name:?}");
        assert_eq!(mac.screen(), ["shared words"], "the old name stays");
    }
}

#[test]
fn values_set_before_the_first_connection_do_not_beat_shared_ones() {
    let mut cloud = Shared::default();
    let dated = |computer: &Computer, date: &str| {
        let mut request = computer.request("a.x", "shared words");
        request.lifetime = Some(ClaimLifetime {
            expires_at: Some(date.to_owned()),
            ..ClaimLifetime::default()
        });
        computer.remember(&request).unwrap();
    };
    let pc = Computer::linked('a', &mut cloud);
    dated(&pc, "2027-01-31");
    pc.sync(&mut cloud);
    let mac = Computer::new('b');
    // A later date would win if it counted as a change.
    dated(&mac, "2028-01-31");
    mac.link(&cloud);
    sync_all(&[&mac, &pc], &mut cloud);
    for computer in [&pc, &mac] {
        let lifetime = computer.active()[0].lifetime.clone().unwrap();
        assert_eq!(lifetime.expires_at.as_deref(), Some("2027-01-31"));
    }
}

#[test]
fn a_folder_from_a_backup_brings_back_neither_forgotten_nor_erased_words() {
    let (pc, mac, mut cloud) = pair();
    for (topic, text) in [
        ("a.x", "forgotten words"),
        ("a.y", "erased words"),
        ("a.z", "stays"),
    ] {
        pc.say(topic, text);
    }
    sync_all(&[&pc, &mac], &mut cloud);
    let old = files(pc.root.path());
    pc.forget("forgotten words").unwrap();
    pc.sync(&mut cloud);
    let marks = BTreeSet::from(["mark".to_owned()]);
    cloud.marks.insert(text_id("erased words"), marks);
    cloud.drop_erased();
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!(pc.screen(), ["stays"]);

    let new = changes(pc.root.path(), &old);
    killed(&old, &new, 0);
    pc.store().rebuild().unwrap();
    assert_eq!(pc.screen().len(), 3);
    for (text, subject) in [
        ("forgotten words", "one"),
        ("forgotten words", "two"),
        ("erased words", "one"),
    ] {
        pc.edit(text, |claim| claim.subject = Some(subject.to_owned()))
            .unwrap();
    }
    assert!(pc.sync(&mut cloud).new_column);
    sync_all(&[&pc, &mac], &mut cloud);
    for computer in [&pc, &mac] {
        assert_eq!(computer.screen(), ["stays"]);
        for (path, bytes) in files(computer.root.path()) {
            let text = String::from_utf8(bytes).unwrap();
            assert!(!text.contains("erased words"), "{}", path.display());
        }
    }
    assert!(!serde_json::to_string(&cloud)
        .unwrap()
        .contains("erased words"));
}

#[test]
fn two_copies_of_a_user_folder_lose_nothing() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "said again");
    pc.say("a.y", "kept");
    sync_all(&[&pc, &mac], &mut cloud);
    // Another computer with the whole folder of the PC.
    let copy = Computer::new('a');
    for (path, bytes) in files(pc.root.path()) {
        let path = copy
            .root
            .path()
            .join(path.strip_prefix(pc.root.path()).unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    copy.store().rebuild().unwrap();
    assert_eq!(copy.screen(), ["kept", "said again"]);
    pc.say("a.x", "said again");
    copy.forget("said again").unwrap();
    copy.say("a.z", "only the copy said it");
    let all = [&pc, &copy, &mac];
    sync_all(&all, &mut cloud);
    for computer in all {
        let screen = ["kept", "only the copy said it", "said again"];
        assert_eq!(computer.screen(), screen);
    }
    assert_eq!(cloud.columns.len(), 2);
}

#[test]
fn a_mark_taken_away_does_not_send_a_hidden_value() {
    let (pc, mac, mut cloud) = pair();
    move_project(&pc, SHOP);
    let mut request = pc.request("a.x", "shared words");
    request.lifetime = Some(ClaimLifetime {
        keep_here: true,
        aliases: vec![format!("{SHOP}/keys")],
        ..ClaimLifetime::default()
    });
    pc.remember(&request).unwrap();
    // The words alone are no secret any more.
    mac.say("a.x", "shared words");
    sync_all(&[&mac, &pc], &mut cloud);
    pc.keep_here("shared words", false).unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    assert!(!serde_json::to_string(&cloud).unwrap().contains("keys"));
    let aliases = |computer: &Computer| {
        let lifetime = computer.active()[0].lifetime.clone();
        lifetime.unwrap_or_default().aliases
    };
    assert_eq!(aliases(&pc), [format!("{SHOP}/keys")], "it stays here");
    assert_eq!(aliases(&mac), NONE);
}

#[test]
fn a_foreign_file_brings_its_values_along() {
    let (pc, mac, mut cloud) = pair();
    pc.say("a.x", "shared words");
    sync_all(&[&pc, &mac], &mut cloud);
    let mut foreign = pc.active().remove(0);
    foreign.normalized_fact = "from a backup".to_owned();
    foreign.subject = Some("release".to_owned());
    foreign.lifetime = Some(ClaimLifetime {
        expires_at: Some("2027-01-31".to_owned()),
        ..ClaimLifetime::default()
    });
    foreign.claim_id = claim_id(&pc.collection, "backup");
    foreign.locator = format!(
        "{CLAIMS_RELATIVE}/{}/{}.md",
        pc.collection, foreign.claim_id
    );
    foreign.digest = claim_digest(&foreign);
    let text = render_claim_markdown(&foreign).unwrap();
    fs::write(pc.root.path().join(&foreign.locator), text).unwrap();
    pc.store().rebuild().unwrap();
    pc.edit("shared words", |claim| {
        claim.lifetime.get_or_insert_default().deprecated = Some(ClaimDeprecation {
            at: NOW.to_owned(),
            reason: "the same".to_owned(),
            replaced_by: Some(foreign.claim_id.clone()),
        });
    })
    .unwrap();
    sync_all(&[&pc, &mac], &mut cloud);
    let seen = mac.active().remove(0);
    assert_eq!(seen.normalized_fact, "from a backup");
    assert_eq!(seen.subject.as_deref(), Some("release"));
    let expires = seen.lifetime.unwrap().expires_at;
    assert_eq!(expires.as_deref(), Some("2027-01-31"));
}

/// Scan one fact into the project of `computer`.
fn scan(computer: &Computer, statement: &str, applicability: Option<&str>) {
    use crate::scan::{ClaimEvidence, ClaimEvidenceKind, ReviewedClaim, ValidatedClaims};
    let claims = ValidatedClaims {
        inventory_digest: sha256_digest(format!("{statement}{applicability:?}").as_bytes()),
        collection_claims: vec![ReviewedClaim {
            schema_version: crate::scan::SCAN_SCHEMA_VERSION,
            claim_id: "purpose".to_owned(),
            kind: crate::scan::ClaimKind::ProjectProfile,
            statement: statement.to_owned(),
            version: None,
            revision: None,
            applicability: applicability.map(str::to_owned),
            evidence: vec![ClaimEvidence {
                locator: "README.md".to_owned(),
                content_digest: sha256_digest(b"evidence"),
                kind: ClaimEvidenceKind::Document,
            }],
            agent_reviewed: true,
            global_promotion_candidate: false,
        }],
        promotion_candidates: Vec::new(),
    };
    let store = computer.store();
    store
        .apply_reviewed_claims(&computer.collection, &claims)
        .unwrap();
}

#[test]
fn no_way_out_takes_a_note_about_a_folder_along() {
    let text = "the project draws maps";
    let note = format!("only in {SHOP}/maps");
    let applies = |computer: &Computer| {
        let scan = computer.active()[0].scan_metadata.clone();
        scan.unwrap().applicability
    };
    // The first connection, when another computer shares the same words.
    let mut cloud = Shared::default();
    let mac = Computer::linked('b', &mut cloud);
    scan(&mac, text, None);
    mac.sync(&mut cloud);
    let pc = Computer::new('a');
    move_project(&pc, SHOP);
    scan(&pc, text, Some(&note));
    pc.link(&cloud);
    sync_all(&[&pc, &mac], &mut cloud);
    assert!(!serde_json::to_string(&cloud).unwrap().contains(SHOP));
    assert_eq!([applies(&pc), applies(&mac)], [Some(note.clone()), None]);
    // The folder moved, so the note hides nothing any more; it stays here all the same.
    move_project(&pc, &format!("{SHOP}-new"));
    sync_all(&[&pc, &mac], &mut cloud);
    assert_eq!([applies(&pc), applies(&mac)], [Some(note.clone()), None]);

    // A mark that is taken away, with and without another computer, and after the note went.
    for (shared, again) in [(true, false), (false, false), (false, true)] {
        let (pc, mac, mut cloud) = pair();
        move_project(&pc, SHOP);
        let id = {
            let root = pin_absolute_directory(pc.root.path(), "user root").unwrap();
            let mut kept = load_columns(&root, &pc.collection).unwrap().unwrap();
            assert!(kept.view().is_empty());
            scan(&pc, text, Some(&note));
            kept = load_columns(&root, &pc.collection).unwrap().unwrap();
            let id = fact_of(&pc.active()[0]).id();
            assert!(kept.is_private(&id), "the note keeps the fact here");
            id
        };
        pc.keep_here(text, true).unwrap();
        if shared {
            scan(&mac, text, None);
            sync_all(&[&mac, &pc], &mut cloud);
        }
        if again {
            scan(&pc, text, None);
        }
        pc.keep_here(text, false).unwrap();
        sync_all(&[&pc, &mac], &mut cloud);
        assert!(!serde_json::to_string(&cloud).unwrap().contains(SHOP));
        let sent = cloud.columns.values().any(|rows| rows.contains_key(&id));
        assert_eq!(sent, shared || again);
    }
}

#[test]
fn a_note_taken_away_is_taken_away_everywhere() {
    let (pc, mac, mut cloud) = pair();
    scan(&pc, "the project draws maps", Some("on paper"));
    sync_all(&[&pc, &mac], &mut cloud);
    let applies = |computer: &Computer| {
        let scan = computer.active()[0].scan_metadata.clone();
        scan.unwrap().applicability
    };
    assert_eq!(applies(&mac).as_deref(), Some("on paper"));
    scan(&mac, "the project draws maps", None);
    sync_all(&[&mac, &pc], &mut cloud);
    assert_eq!([applies(&pc), applies(&mac)], [None, None]);
}

#[test]
fn a_note_of_the_first_connection_is_the_same_everywhere() {
    let text = "the project draws maps";
    let applies = |computer: &Computer| {
        let scan = computer.active()[0].scan_metadata.clone();
        scan.unwrap().applicability
    };
    // Random tags decide whose note counts, so try until both had their turn.
    let mut seen = BTreeSet::new();
    while seen.len() < 2 {
        let mut cloud = Shared::default();
        let mac = Computer::linked('b', &mut cloud);
        scan(&mac, text, None);
        mac.sync(&mut cloud);
        let pc = Computer::new('a');
        scan(&pc, text, Some("on paper"));
        pc.link(&cloud);
        sync_all(&[&pc, &mac], &mut cloud);
        assert_eq!(applies(&pc), applies(&mac));
        seen.insert(applies(&pc));
    }
}

#[test]
fn a_note_that_was_never_sent_stays_when_others_share_the_words() {
    let text = "the project draws maps";
    let note = format!("only in {SHOP}/maps");
    let applies = |computer: &Computer| {
        let scan = computer.active()[0].scan_metadata.clone();
        scan.unwrap().applicability
    };
    // Random tags decide whose statement counts, so try both, also with another note.
    for theirs in [None, Some("on paper")] {
        for _ in 0..14 {
            let (pc, mac, mut cloud) = pair();
            move_project(&pc, SHOP);
            scan(&pc, text, Some(&note));
            pc.sync(&mut cloud);
            scan(&mac, text, theirs);
            sync_all(&[&mac, &pc], &mut cloud);
            assert_eq!(applies(&pc).as_deref(), Some(&*note));
            assert_eq!(applies(&mac).as_deref(), theirs);
            assert!(!serde_json::to_string(&cloud).unwrap().contains(SHOP));
        }
    }
}

#[test]
#[ignore = "open: the private row keeps the replaced note (OV170-411)"]
fn a_note_that_was_taken_away_does_not_leave_after_the_folder_moved() {
    let text = "the project draws maps";
    let note = format!("only in {SHOP}/maps");
    let (pc, mac, mut cloud) = pair();
    move_project(&pc, SHOP);
    scan(&pc, text, Some(&note));
    // The next scan has no note any more; the file agrees.
    scan(&pc, text, None);
    pc.keep_here(text, true).unwrap();
    move_project(&pc, &format!("{SHOP}-new"));
    pc.keep_here(text, false).unwrap();
    let applies = |computer: &Computer| {
        let scan = computer.active()[0].scan_metadata.clone();
        scan.unwrap().applicability
    };
    assert_eq!(applies(&pc), None);
    sync_all(&[&pc, &mac], &mut cloud);
    let sent = serde_json::to_string(&cloud).unwrap().contains(SHOP);
    assert!(!sent, "pc {:?}, mac {:?}", applies(&pc), applies(&mac));
}
