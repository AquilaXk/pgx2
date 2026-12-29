#![forbid(unsafe_code)]

//! Incremental UTF-16 piece-table editor, `BitRankUtfIndex`, undo/redo history, and batch TX.

pub(crate) mod bit_rank;
pub(crate) mod ops;
mod session_core;

#[doc(hidden)]
pub use bit_rank::BitRankUtfIndex;
#[doc(hidden)]
pub use ops::{FindMatch, FindReplaceOptions, ParagraphSpacingIndents};
pub(crate) use session_core::shift_all_snapshot_tables;
#[doc(hidden)]
pub use session_core::*;
