//! How an entry's answer reads: the lines a person is given beside the object the route answered (`docs/api.md`,
//! 「The hosted tool」). Nothing here holds a rule of its own: every line says a field of the object standing
//! beside it, and each note is named by the reference every other entry takes.

use crate::model::note_reference;
use crate::wire::{Access, Folder, NoteBlock, NoteMeta};

/// The most characters a block's line holds of its words; the whole stands in the answer beside the lines.
const LINE_MOST: usize = 300;

/// One note as a line: its reference, its title, whose it is and what the caller holds of it, when it changed,
/// and where it stands.
pub(super) fn note_line(meta: &NoteMeta) -> String {
  let title = if meta.title.is_empty() { "(untitled)" } else { meta.title.as_str() };
  let held = match meta.access {
    Access::Owner => "own".to_owned(),
    Access::Edit => format!("shared by {} to edit", meta.owner),
    Access::Read => format!("shared by {} to read", meta.owner),
  };
  let folder = meta.folder.as_deref().map_or(String::new(), |folder| format!("  in folder {folder}"));
  let trashed = meta.deleted_at.map_or(String::new(), |at| format!("  in the trash since {at}"));
  format!(
    "{}  {title}  {held}  version {}  changed {}{folder}{trashed}",
    note_reference(&meta.owner, &meta.id),
    meta.version,
    meta.changed_at
  )
}

/// One block as a line: its id in brackets, its kind, set in by its depth, and the start of its words.
pub(super) fn block_line(block: &NoteBlock) -> String {
  let indent = "  ".repeat(block.depth);
  let id = if block.block.is_empty() { "-" } else { block.block.as_str() };
  let words: String = block.text.replace('\n', " / ").chars().take(LINE_MOST).collect();
  let words = if words.is_empty() { String::new() } else { format!("  {words}") };
  format!("{indent}[{id}] {}{words}", block.kind)
}

/// One folder as a line: its id, which a list names it by, its name, and the folder it stands in.
pub(super) fn folder_line(folder: &Folder) -> String {
  let parent = folder
    .parent
    .as_deref()
    .map_or("at the top".to_owned(), |parent| format!("in {parent}"));
  format!("{}  {}  {parent}", folder.id, folder.name)
}

/// A page's lines, with the step a reader takes where more stands behind them.
pub(super) fn further(mut lines: Vec<String>, next: Option<String>) -> Vec<String> {
  if let Some(next) = next {
    lines.push(format!("More stand behind these: ask again with after set to {next}."));
  }
  lines
}
