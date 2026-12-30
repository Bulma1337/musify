//! The library sidebar without its widgets: which rows it shows, the local folders and pins, and
//! what may be dragged where.

pub mod dnd;
pub mod model;
pub mod store;

pub use dnd::EntryDrag;
pub use model::{EntryKind, LIKED_KEY, LibraryEntry, LibraryRow, RowMode, build_rows};
pub use store::{LibraryFolder, LibraryPrefs, LibraryStore};
