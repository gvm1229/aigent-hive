//! What is true and what is forbidden: the user's instructions, the work and the open
//! questions of a project, in one store that every session shares.

mod attribution;
mod briefing;
mod commitment;
mod identity;
mod project;
mod question;
mod recent;
mod role;
mod say;
mod seen;
mod settings;
mod state;
mod store;
mod work;

pub use attribution::ai_attribution;
pub use commitment::{Commitment, Scope, Status, Trigger};
pub use identity::project_names;
pub use project::project_root;
pub use question::{Ask, Outcome, Question};
pub use recent::{Message, Recent};
pub use role::{Notice, Role};
pub use say::say;
pub use seen::Seen;
pub use settings::{Language, Settings, Usage, WorkStyle};
pub use state::{Note, State};
pub use store::Store;
pub use work::{Progress, Work, WorkStatus};
