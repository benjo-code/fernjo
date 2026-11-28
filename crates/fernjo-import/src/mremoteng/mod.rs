//! mRemoteNG `confCons.xml` (format 2.6): reading and mapping it for the import (`file`, `map`),
//! planning and writing an export of the connection tree (`export`, `write`) and the value
//! encryption of both (`crypto`).

pub mod crypto;
pub mod export;
pub mod file;
pub mod map;
mod scan;
pub mod write;

pub use file::{Clipped, Inherit, RawDocument, RawKind, RawNode, read};
pub use map::{ImportPlan, PlannedEntry, plan};
