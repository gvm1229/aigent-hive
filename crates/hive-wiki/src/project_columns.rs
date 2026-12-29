//! Shared knowledge of one project on several computers (OV170-411): the rules, without files,
//! network or time.
//!
//! Every computer writes only its own column. A statement gets a random tag, an ending stores the
//! tags it saw, an erasure adds a mark and a row stores the marks its writer knew. Nothing here
//! compares clocks or numbers a database assigned, so commands without a network, a changed cloud
//! and answers that never arrived need no rule of their own.
//!
//! `docs/architecture/shared-project-knowledge.md` numbers the rules named below. Its model checks
//! the same rules; the tests here run its orders and its judge against this code.

use crate::rag::{AssertionStatus, ClaimKind, RagVisibility};
use crate::scan::ScanClaimMetadata;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use unicode_normalization::UnicodeNormalization;

/// Version of the rows and headings in the cloud.
pub const COLUMN_SCHEMA_VERSION: u32 = 1;
/// The reason of an ending that no other fact replaces.
pub const FORGOTTEN: &str = "forgotten";
/// The label whose latest value counts when two computers set it without seeing each other.
const EXPIRES_AT: &str = "expires_at";

/// Makes a new random identifier for each call.
pub type Random<'a> = &'a mut dyn FnMut() -> String;

fn digest(kind: &str, parts: &[&str]) -> String {
    let mut material = kind.to_owned();
    for part in parts {
        material.push('\0');
        material.push_str(part);
    }
    let digest = hive_core::sha256_digest(material.as_bytes());
    digest.trim_start_matches("sha256:").to_owned()
}

/// The number of one statement, the same on every computer: topic and text decide it.
#[must_use]
pub fn fact_id(topic: &str, text: &str) -> String {
    digest("hive-fact-v1", &[topic, text.trim()])
}

/// The number of a text under any topic; an erasure uses it.
#[must_use]
pub fn text_id(text: &str) -> String {
    digest("hive-text-v1", &[text.trim()])
}

/// The form of a project name that decides whether two names are the same (rule 3).
#[must_use]
pub fn project_name(name: &str) -> String {
    let composed = name.nfc().flat_map(char::to_lowercase).collect::<String>();
    let words = composed.split_whitespace().collect::<Vec<_>>();
    words.join(" ").nfc().collect()
}

/// What a fact says.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    /// Claim key.
    pub topic: String,
    /// Normalized fact.
    pub text: String,
    /// Claim class.
    pub kind: ClaimKind,
    /// Evidence status when it was stated.
    pub status: AssertionStatus,
    /// Visibility boundary.
    pub visibility: RagVisibility,
    /// Review metadata of a scanned fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<ScanClaimMetadata>,
}

impl Fact {
    /// Take out the notes of a scan that `hides` finds; they are no part of what is said.
    pub fn hide_notes(&mut self, hides: &dyn Fn(&[u8]) -> bool) {
        let Some(scan) = &mut self.scan else {
            return;
        };
        for note in [
            &mut scan.version,
            &mut scan.source_revision,
            &mut scan.applicability,
        ] {
            if note.as_ref().is_some_and(|note| hides(note.as_bytes())) {
                *note = None;
            }
        }
    }

    /// [`fact_id`] of this fact.
    #[must_use]
    pub fn id(&self) -> String {
        fact_id(&self.topic, &self.text)
    }
}

/// One computer said a fact.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// The fact was here without a command: from before the first connection, or imported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before: bool,
    /// What was said.
    pub fact: Fact,
}

/// One value beside the text, such as a date (rule 10).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Values {
    /// By the number of the change, new for each: more than one only after [`Row::join`]. `null`
    /// takes the value away.
    pub set: BTreeMap<String, Value>,
    /// Older changes that the writers of `set` knew.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub saw: BTreeSet<String>,
}

impl Values {
    fn join(&mut self, other: &Self) {
        self.saw.extend(other.saw.iter().cloned());
        self.set.extend(other.set.clone());
        let Self { set, saw } = self;
        set.retain(|id, _| !saw.contains(id));
    }

    /// The value that counts: of several set apart the later date, else the larger number.
    fn latest(&self, name: &str) -> Option<&Value> {
        let latest = self.set.iter().max_by_key(|(id, value)| {
            // No date is later than every date; ISO dates compare as text.
            let date =
                (name == EXPIRES_AT).then(|| (value.is_null(), value.as_str().unwrap_or("")));
            (date, *id)
        });
        latest.map(|(_, value)| value)
    }
}

/// Everything one computer has to say about one fact.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// Contract version.
    pub schema_version: u32,
    /// [`text_id`] of the fact, also when only another computer said it.
    pub text: String,
    /// What this computer said, by tag. Empty when it only ended or labelled what another one
    /// said; more than one only after [`Self::join`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub statements: BTreeMap<String, Statement>,
    /// Tags of statements that a later one of the same row replaced.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub former: BTreeSet<String>,
    /// By reason, [`FORGOTTEN`] or the fact that replaces this one: the tags it ended (rule 5).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ended: BTreeMap<String, BTreeSet<String>>,
    /// Values beside the text by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, Values>,
    /// Erasure marks of this text its writer knew (rule 20).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub knows: BTreeSet<String>,
}

impl Row {
    fn new(text: &str) -> Self {
        Self {
            schema_version: COLUMN_SCHEMA_VERSION,
            text: text.to_owned(),
            statements: BTreeMap::new(),
            former: BTreeSet::new(),
            ended: BTreeMap::new(),
            labels: BTreeMap::new(),
            knows: BTreeSet::new(),
        }
    }

    /// The statement whose kind counts: one by a command before one without, then the largest tag.
    #[must_use]
    pub fn latest(&self) -> Option<(&str, &Statement)> {
        let said = self.statements.iter();
        let said = said.max_by_key(|(tag, said)| (!said.before, *tag));
        said.map(|(tag, said)| (tag.as_str(), said))
    }

    /// Whether this copy holds everything `other` tells. Commands only ever add to a row, so of two
    /// copies by one writer the later holds the earlier. When neither does, two folders wrote it.
    fn covers(&self, other: &Self) -> bool {
        if self.knows == other.knows {
            self.join(other) == *self
        } else {
            // The writer that knew an erasure started anew; what the other holds is erased.
            other.knows.is_subset(&self.knows)
        }
    }

    /// Rule 2: one row that tells what both copies tell, whatever the order they come together in.
    /// Two copies of one folder can write the same row; choosing one of them would lose what the
    /// other said.
    fn join(&self, other: &Self) -> Self {
        if self.knows != other.knows {
            for (one, two) in [(self, other), (other, self)] {
                if two.knows.is_subset(&one.knows) {
                    return one.clone();
                }
            }
        }
        let mut row = self.clone();
        row.knows = self.knows.intersection(&other.knows).cloned().collect();
        row.former.extend(other.former.iter().cloned());
        row.statements.extend(other.statements.clone());
        let former = &row.former;
        row.statements.retain(|tag, _| !former.contains(tag));
        for (by, tags) in &other.ended {
            let known = row.ended.entry(by.clone()).or_default();
            known.extend(tags.iter().cloned());
        }
        for (name, values) in &other.labels {
            row.labels.entry(name.clone()).or_default().join(values);
        }
        row
    }

    fn is_empty(&self) -> bool {
        self.statements.is_empty() && self.ended.is_empty() && self.labels.is_empty()
    }

    fn say(&mut self, tag: String, statement: Statement) {
        let older = std::mem::take(&mut self.statements);
        self.former.extend(older.into_keys());
        self.statements.insert(tag, statement);
    }

    /// Take out what `hides` finds in statements and values that `older`, the row as it was before
    /// this command, does not have. What is there already cannot be called back.
    fn seal(&mut self, older: Option<&Self>, hides: &dyn Fn(&[u8]) -> bool) {
        for (tag, said) in &mut self.statements {
            let known = |older: &Self| older.statements.contains_key(tag);
            if older.is_some_and(known) {
                continue;
            }
            said.fact.hide_notes(hides);
        }
        for (name, values) in &mut self.labels {
            let older = older.and_then(|older| older.labels.get(name));
            values.set.retain(|id, value| {
                older.is_some_and(|older| older.set.contains_key(id))
                    || !hides(value.to_string().as_bytes())
            });
        }
    }
}

/// The first line of a column. The name alone decides which columns belong together (rule 3).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Heading {
    /// Contract version.
    pub schema_version: u32,
    /// How often it was changed.
    pub n: u64,
    /// Project name as the user sees it.
    pub name: String,
    /// New for each change.
    #[serde(default)]
    pub id: String,
    /// Changes its writer made before.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub saw: BTreeSet<String>,
    /// Name of the computer in the list of computers, such as "Windows computer 1".
    pub computer: String,
    /// Digest of the first commit, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
}

impl Heading {
    fn covers(&self, other: &Self) -> bool {
        self.id == other.id || self.saw.contains(&other.id)
    }

    /// Rule 2: a name has to be one of the two. The one changed more often counts, then the number
    /// of the change decides, so every computer picks the same.
    fn newer(&self, other: &Self) -> bool {
        (self.n, &self.id) > (other.n, &other.id)
    }
}

/// Rows of one column by fact.
pub type Column = BTreeMap<String, Row>;

/// What the computers share: all columns with their headings, and the erasure marks.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shared {
    /// By column.
    #[serde(default)]
    pub headings: BTreeMap<String, Heading>,
    /// By column, then by fact.
    #[serde(default)]
    pub columns: BTreeMap<String, Column>,
    /// Erasure marks by [`text_id`]. They are only ever added (rule 19).
    #[serde(default)]
    pub marks: BTreeMap<String, BTreeSet<String>>,
}

impl Shared {
    /// Whether the writer of the row knew every erasure of its text (rule 20).
    fn is_alive(&self, row: &Row) -> bool {
        self.marks
            .get(&row.text)
            .is_none_or(|marks| marks.is_subset(&row.knows))
    }

    fn row(&self, column: &str, fact: &str) -> Option<&Row> {
        self.columns.get(column)?.get(fact)
    }

    /// Take over what `other` has and this side lacks or has in an older form.
    pub fn merge(&mut self, other: &Self) {
        let news = other.missing_in(self);
        self.headings.extend(news.headings);
        for (column, rows) in news.columns {
            let known = self.columns.entry(column).or_default();
            for (fact, row) in rows {
                let row = known
                    .get(&fact)
                    .map_or(row.clone(), |known| known.join(&row));
                known.insert(fact, row);
            }
        }
        for (text, marks) in news.marks {
            self.marks.entry(text).or_default().extend(marks);
        }
    }

    /// What `other` lacks or has in an older form. Rows of an erased text never count.
    #[must_use]
    pub fn missing_in(&self, other: &Self) -> Self {
        let mut missing = Self::default();
        for (column, heading) in &self.headings {
            let known = other.headings.get(column);
            if known.is_none_or(|known| heading.newer(known)) {
                missing.headings.insert(column.clone(), heading.clone());
            }
        }
        for (column, rows) in &self.columns {
            let news = rows
                .iter()
                .filter(|(_, row)| self.is_alive(row) && other.is_alive(row))
                .filter(|(fact, row)| {
                    let known = other.row(column, fact);
                    known.is_none_or(|known| !known.covers(row))
                })
                .map(|(fact, row)| (fact.clone(), row.clone()))
                .collect::<Column>();
            if !news.is_empty() {
                missing.columns.insert(column.clone(), news);
            }
        }
        for (text, marks) in &self.marks {
            let known = other.marks.get(text);
            let news = marks
                .iter()
                .filter(|mark| known.is_none_or(|known| !known.contains(*mark)))
                .cloned()
                .collect::<BTreeSet<_>>();
            if !news.is_empty() {
                missing.marks.insert(text.clone(), news);
            }
        }
        missing
    }

    /// Remove the rows of erased texts. Returns their columns and facts.
    pub fn drop_erased(&mut self) -> Vec<(String, String)> {
        let marks = std::mem::take(&mut self.marks);
        let mut dropped = Vec::new();
        for (column, rows) in &mut self.columns {
            rows.retain(|fact, row| {
                let alive = marks
                    .get(&row.text)
                    .is_none_or(|marks| marks.is_subset(&row.knows));
                if !alive {
                    dropped.push((column.clone(), fact.clone()));
                }
                alive
            });
        }
        self.columns.retain(|_, rows| !rows.is_empty());
        self.marks = marks;
        dropped
    }
}

/// One fact of the screen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shown {
    /// What it says.
    pub fact: Fact,
    /// Why it is no longer current: [`FORGOTTEN`] or the fact that replaces it.
    pub ended_by: Option<String>,
    /// Values beside the text by name.
    pub labels: BTreeMap<String, Value>,
    /// It was here before the first connection and another computer has it too, so nobody can tell
    /// who wrote it.
    pub unknown_author: bool,
}

impl Shown {
    /// Whether the fact counts now.
    #[must_use]
    pub const fn is_current(&self) -> bool {
        self.ended_by.is_none()
    }
}

/// Why a command changes nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The copy of the columns is gone; connect once first (rule 17).
    NoCopy,
    /// Another computer may have the fact already, so it cannot become private (rule 14).
    AlreadyShared,
    /// The fact is not on the screen of this project (rule 12).
    NotHere,
}

impl Display for Refusal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NoCopy => "the copy of the shared project knowledge is gone; connect once first",
            Self::AlreadyShared => "another computer may already have this knowledge",
            Self::NotHere => "this knowledge is not in this project now",
        })
    }
}

impl Error for Refusal {}

/// One computer's copy of everything about one project folder.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Columns {
    /// All columns this computer received, and its own.
    pub shared: Shared,
    /// The column this computer writes.
    own: String,
    /// Its earlier columns (rule 17).
    #[serde(default)]
    earlier: BTreeSet<String>,
    /// The earlier columns that a copy of this folder may still write.
    #[serde(default)]
    split: BTreeSet<String>,
    /// The column that never leaves this computer (rule 13).
    #[serde(default)]
    private: Column,
    /// Facts of the own column that the cloud has not confirmed.
    #[serde(default)]
    unsent: BTreeSet<String>,
    /// The copy of the columns is gone: only unsent rows, marks and the private column are left.
    #[serde(default)]
    lost: bool,
}

/// What must outlive the received copy: a small file of its own that commands write too.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    /// Contract version.
    pub schema_version: u32,
    /// The column this computer writes.
    own: String,
    /// Headings of the own and the earlier columns; all others are other computers'.
    headings: BTreeMap<String, Heading>,
    /// The earlier columns that a copy of this folder may still write.
    #[serde(default)]
    split: BTreeSet<String>,
    /// Rows of the own column the cloud has not confirmed.
    #[serde(default)]
    unsent: Column,
    /// The column that never leaves this computer.
    #[serde(default)]
    private: Column,
    /// Known erasure marks (rule 21).
    #[serde(default)]
    marks: BTreeMap<String, BTreeSet<String>>,
}

impl Columns {
    /// The two files of this state: what must be kept, and the copy that can be received again.
    #[must_use]
    pub fn parts(&self) -> (Kept, &Shared) {
        let mine = |column: &String| *column == self.own || self.earlier.contains(column);
        let headings = self.shared.headings.iter();
        let headings = headings.filter(|(column, _)| mine(column));
        let own = self.shared.columns.get(&self.own).into_iter().flatten();
        let unsent = own.filter(|(fact, _)| self.unsent.contains(*fact));
        let kept = Kept {
            schema_version: COLUMN_SCHEMA_VERSION,
            own: self.own.clone(),
            headings: headings
                .map(|(id, heading)| (id.clone(), heading.clone()))
                .collect(),
            split: self.split.clone(),
            unsent: unsent
                .map(|(fact, row)| (fact.clone(), row.clone()))
                .collect(),
            private: self.private.clone(),
            marks: self.shared.marks.clone(),
        };
        (kept, &self.shared)
    }

    /// Put the two files together. Without the copy, or with one of another column, only what was
    /// kept is known and [`Self::is_lost`] holds.
    #[must_use]
    pub fn from_parts(kept: Kept, copy: Option<Shared>) -> Self {
        let copy = copy.filter(|copy| copy.headings.contains_key(&kept.own));
        let lost = copy.is_none();
        let mut shared = copy.unwrap_or_default();
        let earlier = kept.headings.keys().filter(|column| **column != kept.own);
        let earlier = earlier.cloned().collect();
        let unsent = kept.unsent.keys().cloned().collect();
        let mut news = Shared {
            headings: kept.headings,
            columns: BTreeMap::new(),
            marks: kept.marks,
        };
        if !kept.unsent.is_empty() {
            news.columns.insert(kept.own.clone(), kept.unsent);
        }
        shared.marks_from(&news);
        shared.merge(&news);
        Self {
            shared,
            own: kept.own,
            earlier,
            split: kept.split,
            private: kept.private,
            unsent,
            lost,
        }
    }

    /// Start a column for a project folder.
    #[must_use]
    pub fn new(mut heading: Heading, random: Random<'_>) -> Self {
        let own = random();
        heading.id = random();
        let mut shared = Shared::default();
        shared.headings.insert(own.clone(), heading);
        Self {
            shared,
            own,
            earlier: BTreeSet::new(),
            split: BTreeSet::new(),
            private: Column::new(),
            unsent: BTreeSet::new(),
            lost: false,
        }
    }

    /// The column this computer writes.
    #[must_use]
    pub fn own(&self) -> &str {
        &self.own
    }

    /// The earlier columns of this computer.
    #[must_use]
    pub const fn earlier(&self) -> &BTreeSet<String> {
        &self.earlier
    }

    /// Those of [`Self::earlier`] that were left because this folder is a copy or came from a
    /// backup. Another computer may still write them, so nothing renames them unasked.
    #[must_use]
    pub const fn split(&self) -> &BTreeSet<String> {
        &self.split
    }

    /// Whether the copy of the columns is gone.
    #[must_use]
    pub const fn is_lost(&self) -> bool {
        self.lost
    }

    /// Whether the cloud has not confirmed something of the own column.
    #[must_use]
    pub fn has_unsent(&self) -> bool {
        !self.unsent.is_empty()
    }

    /// Whether the fact was stated here only for this computer.
    #[must_use]
    pub fn is_private(&self, fact: &str) -> bool {
        self.private
            .get(fact)
            .is_some_and(|row| !row.statements.is_empty())
    }

    /// Whether any column that leaves this computer has a row of the fact.
    #[must_use]
    pub fn is_shared(&self, fact: &str) -> bool {
        self.shared
            .columns
            .values()
            .any(|rows| rows.contains_key(fact))
    }

    /// Whether any column, the private one too, states the fact. Only then can it be ended or
    /// replace another one.
    #[must_use]
    pub fn is_known(&self, fact: &str) -> bool {
        self.text_of(fact).is_some()
    }

    /// The name of the project of this folder.
    #[must_use]
    pub fn name(&self) -> &str {
        self.shared
            .headings
            .get(&self.own)
            .map_or("", |heading| heading.name.as_str())
    }

    /// The columns of this project and their rows, the private one last.
    fn rows(&self) -> impl Iterator<Item = (&str, &str, &Row)> {
        let name = project_name(self.name());
        self.shared
            .columns
            .iter()
            .filter(move |(column, _)| {
                let heading = self.shared.headings.get(*column);
                heading.is_some_and(|heading| project_name(&heading.name) == name)
            })
            .flat_map(|(column, rows)| {
                rows.iter()
                    .map(move |(fact, row)| (column.as_str(), fact.as_str(), row))
            })
            .chain(
                self.private
                    .iter()
                    .map(|(fact, row)| ("", fact.as_str(), row)),
            )
            .filter(|(_, _, row)| self.shared.is_alive(row))
    }

    /// The screen: every fact of this project, computed from all columns (rules 6 to 10).
    #[must_use]
    pub fn view(&self) -> BTreeMap<String, Shown> {
        let mut by_fact = BTreeMap::<&str, Vec<(&str, &Row)>>::new();
        for (column, fact, row) in self.rows() {
            by_fact.entry(fact).or_default().push((column, row));
        }
        by_fact.retain(|_, rows| rows.iter().any(|(_, row)| !row.statements.is_empty()));
        let mut reasons = BTreeMap::<&str, BTreeSet<&str>>::new();
        let mut covered = BTreeMap::<&str, BTreeSet<&str>>::new();
        for (fact, rows) in &by_fact {
            let valid = rows
                .iter()
                .flat_map(|(_, row)| &row.ended)
                .filter(|(by, _)| {
                    let by = by.as_str();
                    by == FORGOTTEN || (by != *fact && by_fact.contains_key(by))
                })
                .collect::<Vec<_>>();
            let tags = valid
                .iter()
                .flat_map(|(_, tags)| tags.iter())
                .map(String::as_str)
                .collect::<BTreeSet<_>>();
            let open = rows
                .iter()
                .flat_map(|(_, row)| &row.statements)
                .any(|(tag, said)| !said.before && !tags.contains(tag.as_str()));
            if !valid.is_empty() && !open {
                let by = valid.iter().map(|(by, _)| by.as_str()).collect();
                reasons.insert(fact, by);
            }
            covered.insert(fact, tags);
        }
        let ended = follow(reasons);
        by_fact
            .iter()
            .filter_map(|(fact, rows)| {
                let ended_by = ended.get(fact).map(|by| (*by).to_owned());
                let shown = shown(rows, &covered[fact], ended_by)?;
                Some(((*fact).to_owned(), shown))
            })
            .collect()
    }

    /// Every statement of a fact on the screen. The older ones count too: a copy of the folder may
    /// still hold one of them as its latest.
    fn tags(&self, fact: &str) -> BTreeSet<String> {
        self.rows()
            .filter(|(_, other, _)| *other == fact)
            .flat_map(|(_, _, row)| row.statements.keys().chain(&row.former))
            .cloned()
            .collect()
    }

    /// The row a command changes, with the marks known now.
    fn write(&mut self, fact: &str, text: &str, private: bool) -> &mut Row {
        let knows = self.shared.marks.get(text).cloned().unwrap_or_default();
        let column = if private {
            &mut self.private
        } else {
            self.unsent.insert(fact.to_owned());
            self.shared.columns.entry(self.own.clone()).or_default()
        };
        let row = column
            .entry(fact.to_owned())
            .or_insert_with(|| Row::new(text));
        row.knows = knows;
        row
    }

    const fn ready(&self) -> Result<(), Refusal> {
        if self.lost {
            Err(Refusal::NoCopy)
        } else {
            Ok(())
        }
    }

    /// Say a fact (rule 4). A fact that is private already stays private.
    ///
    /// # Errors
    ///
    /// Returns a refusal when the copy is gone, or when a shared fact should become private.
    pub fn say(&mut self, fact: &Fact, private: bool, random: Random<'_>) -> Result<(), Refusal> {
        self.ready()?;
        let id = fact.id();
        if private && !self.is_private(&id) && self.is_shared(&id) {
            return Err(Refusal::AlreadyShared);
        }
        let private = private || self.is_private(&id);
        self.state(fact, &id, private, false, random);
        Ok(())
    }

    fn state(&mut self, fact: &Fact, id: &str, private: bool, before: bool, random: Random<'_>) {
        let tag = random();
        let fact = fact.clone();
        let text = text_id(&fact.text);
        self.write(id, &text, private)
            .say(tag, Statement { before, fact });
    }

    /// End a fact, because it is forgotten or because `by` replaces it (rule 5).
    ///
    /// # Errors
    ///
    /// Returns a refusal when the copy is gone or a fact is not on the screen.
    pub fn end(&mut self, fact: &str, by: Option<&str>) -> Result<(), Refusal> {
        self.ready()?;
        let text = self.text_of(fact).ok_or(Refusal::NotHere)?;
        if by.is_some_and(|by| self.text_of(by).is_none()) {
            return Err(Refusal::NotHere);
        }
        let private = self.is_private(fact) || by.is_some_and(|by| self.is_private(by));
        let seen = self.tags(fact);
        let row = self.write(fact, &text, private);
        let reason = by.unwrap_or(FORGOTTEN).to_owned();
        row.ended.entry(reason).or_default().extend(seen);
        Ok(())
    }

    fn text_of(&self, fact: &str) -> Option<String> {
        self.rows()
            .find(|(_, other, row)| *other == fact && !row.statements.is_empty())
            .map(|(_, _, row)| row.text.clone())
    }

    /// Set one value beside the text (rule 10).
    ///
    /// # Errors
    ///
    /// Returns a refusal when the copy is gone or the fact is not on the screen.
    pub fn label(
        &mut self,
        fact: &str,
        name: &str,
        value: Value,
        random: Random<'_>,
    ) -> Result<(), Refusal> {
        self.ready()?;
        let text = self.text_of(fact).ok_or(Refusal::NotHere)?;
        let saw = self
            .rows()
            .filter(|(_, other, _)| *other == fact)
            .filter_map(|(_, _, row)| row.labels.get(name))
            .flat_map(|values| values.set.keys().chain(&values.saw).cloned())
            .collect::<BTreeSet<_>>();
        let private = self.is_private(fact);
        let id = random();
        let row = self.write(fact, &text, private);
        let set = BTreeMap::from([(id, value)]);
        row.labels.insert(name.to_owned(), Values { set, saw });
        Ok(())
    }

    /// Allow a private fact to leave (rule 15). It takes along what it ended, but no other private
    /// fact and no reason that is still private.
    ///
    /// # Errors
    ///
    /// Returns a refusal when the copy is gone or the fact is not private.
    pub fn release(&mut self, fact: &str) -> Result<(), Refusal> {
        self.ready()?;
        if !self.is_private(fact) {
            return Err(Refusal::NotHere);
        }
        for (other, mut row) in std::mem::take(&mut self.private) {
            let itself = other == fact;
            let mut goes = BTreeMap::new();
            // An ending of what another computer said goes along. Without a public row the fact was
            // private, and its words were erased here: not even its number may leave.
            if itself || (row.statements.is_empty() && self.is_shared(&other)) {
                for (by, tags) in std::mem::take(&mut row.ended) {
                    let leaves = by == fact || (itself && (by == FORGOTTEN || self.is_shared(&by)));
                    let side = if leaves { &mut goes } else { &mut row.ended };
                    side.insert(by, tags);
                }
            }
            if itself || !goes.is_empty() {
                let column = self.shared.columns.entry(self.own.clone()).or_default();
                let public = column
                    .entry(other.clone())
                    .or_insert_with(|| Row::new(&row.text));
                public.knows.extend(row.knows.iter().cloned());
                for (by, tags) in goes {
                    public.ended.entry(by).or_default().extend(tags);
                }
                if itself {
                    let older = std::mem::take(&mut public.statements);
                    public.former.extend(older.into_keys());
                    public.former.append(&mut row.former);
                    public.statements.append(&mut row.statements);
                    for (name, values) in std::mem::take(&mut row.labels) {
                        public.labels.entry(name).or_default().join(&values);
                    }
                }
                self.unsent.insert(other.clone());
            }
            if !row.is_empty() {
                self.private.insert(other, row);
            }
        }
        Ok(())
    }

    /// Take over facts that are current here without a command: the first connection, an import, or
    /// what is left after the copy was lost (rule 16).
    pub fn join(&mut self, here: &[Fact], random: Random<'_>) {
        for fact in here {
            let id = fact.id();
            let erased = self.shared.marks.contains_key(&text_id(&fact.text));
            let mine = self.shared.row(&self.own, &id);
            let said = mine.is_some_and(|row| !row.statements.is_empty());
            if !erased && !said && !self.is_private(&id) {
                self.state(fact, &id, false, true, random);
            }
        }
    }

    /// Keep a fact private that was private before the first connection, even when another
    /// computer shares the same words.
    pub fn keep_private(&mut self, fact: &Fact, random: Random<'_>) {
        let id = fact.id();
        if !self.is_private(&id) {
            self.state(fact, &id, true, false, random);
        }
    }

    /// Take over what the cloud has. `here` are the facts that are current in the files now; they
    /// matter only when this computer goes on in a new column (rule 17).
    ///
    /// Returns whether it does.
    pub fn receive(&mut self, cloud: &Shared, here: &[Fact], random: Random<'_>) -> bool {
        self.shared.marks_from(cloud);
        self.drop_erased();
        let split = self.is_split(cloud);
        let moves = self.lost || split;
        if moves {
            self.take_new_column(cloud, split, random);
        }
        self.lost = false;
        self.shared.merge(cloud);
        self.drop_erased();
        // What the cloud has did arrive, even when its answer never came.
        self.confirm(cloud);
        if moves {
            let unknown = here
                .iter()
                .filter(|fact| !self.is_shared(&fact.id()))
                .cloned()
                .collect::<Vec<_>>();
            self.join(&unknown, random);
        }
        self.follow_released();
        moves
    }

    /// Move endings out of the private column once the ended fact and the reason are both public.
    /// A release leaves an ending behind while no column has the other fact, as after the copy was
    /// lost; without this the computers would never agree again (rule 15).
    fn follow_released(&mut self) {
        let mut ready = Vec::new();
        for (fact, row) in &self.private {
            if row.statements.is_empty() && self.is_shared(fact) {
                let public = |by: &&String| self.is_shared(by) && !self.is_private(by);
                let reasons = row.ended.keys().filter(public);
                ready.extend(reasons.map(|by| (fact.clone(), by.clone())));
            }
        }
        for (fact, by) in ready {
            let Some(row) = self.private.get_mut(&fact) else {
                continue;
            };
            let text = row.text.clone();
            let tags = row.ended.remove(&by).unwrap_or_default();
            let public = self.write(&fact, &text, false);
            public.ended.entry(by).or_default().extend(tags);
        }
        self.private.retain(|_, row| !row.is_empty());
    }

    /// Whether the cloud has something in the own column that this folder did not write: the folder
    /// is a copy, or came back from a backup (rule 17). What this folder sent without hearing the
    /// answer, and older rows of another cloud, are covered by its own rows.
    fn is_split(&self, cloud: &Shared) -> bool {
        let heading = || {
            let theirs = cloud.headings.get(&self.own)?;
            let known = self.shared.headings.get(&self.own)?;
            // A name that only the other copy changed is taken over, or the folder would lose
            // everything that went along with the name.
            Some(!known.covers(theirs) && !theirs.covers(known))
        };
        let foreign = |(fact, row): (&String, &Row)| {
            let known = self.shared.row(&self.own, fact);
            self.shared.is_alive(row) && known.is_none_or(|known| !known.covers(row))
        };
        let rows = cloud.columns.get(&self.own);
        heading().unwrap_or(false) || rows.into_iter().flatten().any(foreign)
    }

    /// Go on in a new column. What the cloud does not have goes along with its tags; the older
    /// column stays as the cloud has it.
    fn take_new_column(&mut self, cloud: &Shared, split: bool, random: Random<'_>) {
        let older = std::mem::replace(&mut self.own, random());
        let theirs = cloud.headings.get(&older);
        if let Some(heading) = self.shared.headings.get(&older) {
            let heading = theirs
                .filter(|theirs| theirs.covers(heading))
                .unwrap_or(heading)
                .clone();
            let heading = Heading {
                n: 1,
                id: random(),
                saw: BTreeSet::new(),
                ..heading
            };
            self.shared.headings.insert(self.own.clone(), heading);
        }
        if let Some(heading) = theirs {
            self.shared.headings.insert(older.clone(), heading.clone());
        }
        let mut moved = Column::new();
        if let Some(rows) = self.shared.columns.get_mut(&older) {
            let unsent = &self.unsent;
            rows.retain(|fact, row| {
                let there = cloud.row(&older, fact);
                let goes = unsent.contains(fact) && there.is_none_or(|there| !there.covers(row));
                if goes {
                    moved.insert(fact.clone(), row.clone());
                }
                !goes
            });
        }
        self.unsent = moved.keys().cloned().collect();
        if !moved.is_empty() {
            self.shared.columns.insert(self.own.clone(), moved);
        }
        if split {
            self.split.insert(older.clone());
        }
        self.earlier.insert(older);
    }

    /// What the cloud lacks. Any computer sends any row it has in a newer form (rule 2); the
    /// private column is never part of it.
    #[must_use]
    pub fn to_send(&self, cloud: &Shared) -> Shared {
        if self.lost {
            return Shared::default();
        }
        self.shared.missing_in(cloud)
    }

    /// The cloud took `sent`. Rows that changed since then still wait.
    pub fn confirm(&mut self, sent: &Shared) {
        let Self {
            shared,
            own,
            unsent,
            ..
        } = self;
        unsent.retain(|fact| {
            let there = sent.row(own, fact);
            let waits = |row: &Row| there.is_none_or(|there| !there.covers(row));
            shared.row(own, fact).is_some_and(waits)
        });
    }

    /// Forget the received columns, as when their file is gone.
    pub fn lose_copy(&mut self) {
        let unsent = std::mem::take(&mut self.shared.columns)
            .remove(&self.own)
            .into_iter()
            .flatten()
            .filter(|(fact, _)| self.unsent.contains(fact))
            .collect::<Column>();
        if !unsent.is_empty() {
            self.shared.columns.insert(self.own.clone(), unsent);
        }
        let Self {
            shared,
            own,
            earlier,
            ..
        } = self;
        shared
            .headings
            .retain(|column, _| column == own || earlier.contains(column));
        self.lost = true;
    }

    /// Add an erasure mark the cloud accepted (rule 19) and drop what it covers.
    pub fn erased(&mut self, text: &str, mark: String) {
        let marks = self.shared.marks.entry(text.to_owned()).or_default();
        marks.insert(mark);
        self.drop_erased();
    }

    /// Delete a private text that no column has. Nothing about it may leave this computer. What
    /// this computer ended about the same words under another topic stays; it holds no text.
    pub fn erase_private(&mut self, text: &str) {
        self.private.retain(|_, row| {
            if row.text == text {
                row.statements.clear();
                row.labels.clear();
            }
            !row.is_empty()
        });
    }

    fn drop_erased(&mut self) {
        for (column, fact) in self.shared.drop_erased() {
            if column == self.own {
                self.unsent.remove(&fact);
            }
        }
        let Self {
            shared, private, ..
        } = self;
        private.retain(|_, row| shared.is_alive(row));
    }

    /// The last look at what leaves: whatever this command put into the own column, by any way,
    /// loses the notes and values that `hides` finds. `older` is the state before the command.
    pub fn seal(&mut self, older: Option<&Self>, hides: &dyn Fn(&[u8]) -> bool) {
        let Some(rows) = self.shared.columns.get_mut(&self.own) else {
            return;
        };
        for (fact, row) in rows {
            let before = older.and_then(|older| older.shared.row(&older.own, fact));
            row.seal(before, hides);
        }
    }

    /// Give the own column, and the chosen earlier ones, another project name (rule 23).
    pub fn rename(&mut self, name: &str, also: &BTreeSet<String>, random: Random<'_>) {
        let own = std::iter::once(&self.own);
        for column in own.chain(also.intersection(&self.earlier)) {
            if let Some(heading) = self.shared.headings.get_mut(column) {
                heading.n += 1;
                let before = std::mem::replace(&mut heading.id, random());
                heading.saw.insert(before);
                name.clone_into(&mut heading.name);
            }
        }
    }
}

impl Shared {
    fn marks_from(&mut self, other: &Self) {
        for (text, marks) in &other.marks {
            let known = self.marks.entry(text.clone()).or_default();
            known.extend(marks.iter().cloned());
        }
    }
}

/// Rule 9: follow every reason until it reaches a current or a forgotten fact. Facts that lead
/// nowhere form rings; the smallest fact of a ring stays current. Returns the reason to show.
fn follow<'a>(mut ended: BTreeMap<&'a str, BTreeSet<&'a str>>) -> BTreeMap<&'a str, &'a str> {
    let mut settled = BTreeMap::<&str, &str>::new();
    loop {
        let found = ended
            .iter()
            .filter(|(fact, _)| !settled.contains_key(*fact))
            .filter_map(|(fact, reasons)| {
                let holds = |by: &&&str| {
                    **by == FORGOTTEN || settled.contains_key(**by) || !ended.contains_key(**by)
                };
                Some((*fact, *reasons.iter().find(holds)?))
            })
            .collect::<Vec<_>>();
        if !found.is_empty() {
            settled.extend(found);
            continue;
        }
        let open = |fact: &str| ended.contains_key(fact) && !settled.contains_key(fact);
        let in_ring = |start: &str| {
            let mut seen = BTreeSet::new();
            let mut next = ended[start].iter().copied().collect::<Vec<_>>();
            while let Some(fact) = next.pop() {
                if open(fact) && seen.insert(fact) {
                    next.extend(&ended[fact]);
                }
            }
            seen.contains(start)
        };
        let Some(kept) = ended
            .keys()
            .copied()
            .find(|fact| open(fact) && in_ring(fact))
        else {
            return settled;
        };
        ended.remove(kept);
    }
}

fn shown(
    rows: &[(&str, &Row)],
    covered: &BTreeSet<&str>,
    ended_by: Option<String>,
) -> Option<Shown> {
    let said = rows
        .iter()
        .flat_map(|(_, row)| &row.statements)
        .collect::<Vec<_>>();
    let (_, latest) = said
        .iter()
        .max_by_key(|(tag, _)| (!covered.contains(tag.as_str()), *tag))?;
    let mut names = BTreeMap::<&str, Values>::new();
    for (name, values) in rows.iter().flat_map(|(_, row)| &row.labels) {
        names.entry(name).or_default().join(values);
    }
    let labels = names
        .into_iter()
        .filter_map(|(name, values)| Some((name.to_owned(), values.latest(name)?.clone())))
        .collect();
    // Copies of one folder share a column, so two statements in one row have one author.
    let authors = rows.iter().filter(|(_, row)| !row.statements.is_empty());
    let unknown = |(_, row): &(&str, &Row)| row.latest().is_some_and(|(_, said)| said.before);
    Some(Shown {
        fact: latest.fact.clone(),
        ended_by,
        labels,
        unknown_author: authors.count() > 1 && rows.iter().any(unknown),
    })
}

#[cfg(test)]
mod tests;
