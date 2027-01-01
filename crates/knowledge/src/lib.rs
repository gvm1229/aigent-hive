//! What agents learned and should know again later: one fact per Markdown file that a person
//! can read and edit. Nothing derived is stored.

mod date;
mod fact;
mod sensitive;
mod store;
mod words;

pub use date::today;
pub use fact::Fact;
pub use sensitive::{Sensitive, sensitive};
pub use store::{Added, Knowledge, New, Reach};
