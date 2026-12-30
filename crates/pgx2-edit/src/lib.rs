#![forbid(unsafe_code)]

//! Incremental UTF-16 piece-table editor, `BitRankUtfIndex`, undo/redo history, and batch TX.

pub(crate) mod bit_rank;
pub(crate) mod ops;
mod session_core;

#[doc(hidden)]
pub use bit_rank::BitRankUtfIndex;
#[doc(hidden)]
pub use ops::{FindMatch, FindReplaceOptions, ParagraphSpacingIndents};
pub(crate) use session_core::{
    shift_all_snapshot_tables, RunTablesBackup, TransactionRecord, UndoAction,
};
#[doc(hidden)]
pub use session_core::{
    splice_style_run, EditError, FusedReplaceInterval, ImeComposition, ParagraphSpanIndex,
    UtfIndex, DEFAULT_MAX_UNDO_ENTRIES,
};
pub use session_core::{EditorSession, Utf16Offset, Utf8Offset};
