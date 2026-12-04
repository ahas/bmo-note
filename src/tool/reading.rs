//! The reading entries of the hosted tool (`docs/api.md`, 「The hosted tool」): the person's notes listed, searched
//! and read with their blocks, and their folders. Each entry is one call of the service's route, under the same
//! names and with the same fields, answered for the person whose own words the turn the call answers holds: no
//! entry is given an account to read for, and a note is named by its reference, which says which note it is and
//! never who reaches it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::showing::{block_line, folder_line, further, note_line};
use super::{Answer, Calling, Entry, Schemas, schemas_of, written};
use crate::doc::blocks;
use crate::model::{list_cursor, note_reference, reference_parts};
use crate::wire::{Folder, ListOrder, Note, NoteBlock, NoteMeta, Page, SearchHit, SearchOrder};

/// Which of the person's notes a list or a search reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum View {
  /// The person's own live notes.
  #[default]
  Mine,
  /// The live notes other people share with the person.
  Shared,
  /// The person's own notes in the trash.
  Trash,
}

impl View {
  fn word(self) -> &'static str {
    match self {
      Self::Mine => "mine",
      Self::Shared => "shared",
      Self::Trash => "trash",
    }
  }
}

/// A note as a list answers it: its metadata and the reference every other entry names it by.
#[derive(Serialize, JsonSchema)]
struct Listed {
  #[serde(flatten)]
  meta: NoteMeta,
  /// `<owner>:<id>`, what `note_read` and the writing entries take as `note`.
  #[serde(rename = "ref")]
  reference: String,
}

impl From<NoteMeta> for Listed {
  fn from(meta: NoteMeta) -> Self {
    let reference = note_reference(&meta.owner, &meta.id);
    Self { meta, reference }
  }
}

/// `note_list`: one page of the person's notes in the order asked.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_list input")]
struct ListAsk {
  /// `mine` where none is asked: the person's own live notes; `shared`, the notes shared with them; `trash`, their
  /// own notes in the trash.
  #[serde(default)]
  view: Option<View>,
  /// With `mine` alone: the folder's id, as `note_folders` names it, for the notes standing in it, or the empty
  /// string for the notes standing in no folder.
  #[serde(default)]
  folder: Option<String>,
  /// `changed` (newest changed first) where none is asked, `created` or `title`.
  #[serde(default)]
  sort: Option<ListOrder>,
  /// The `after` the page before answered: the page after it.
  #[serde(default)]
  after: Option<String>,
  /// 1 to 200; 50 where none is given.
  #[serde(default)]
  #[schemars(range(min = 1, max = 200))]
  limit: Option<i64>,
}

/// What `note_list` answers.
#[derive(Serialize, JsonSchema)]
struct ListOut {
  items: Vec<Listed>,
  /// Whether more notes stand behind these.
  more: bool,
  /// Where `more` is true, what the next page is asked with as `after`.
  #[serde(skip_serializing_if = "Option::is_none")]
  after: Option<String>,
}

pub struct NoteList;

crate::tool_entry!(NoteList);

impl Entry for NoteList {
  const NAME: &'static str = "note_list";

  fn schemas(&self) -> Schemas {
    schemas_of::<ListAsk, ListOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: ListAsk = call.ask()?;
    let view = ask.view.unwrap_or_default();
    let order = ask.sort.unwrap_or_default();
    let mut query = vec![("limit", ask.limit.unwrap_or(50).to_string())];
    match view {
      View::Mine => {}
      View::Shared => query.push(("shared", "true".to_owned())),
      View::Trash => query.push(("deleted", "true".to_owned())),
    }
    if let Some(folder) = ask.folder {
      query.push(("folder", folder));
    }
    if let Some(sort) = ask.sort {
      query.push(("sort", written(&sort)?.as_str().unwrap_or_default().to_owned()));
    }
    if let Some(after) = ask.after {
      query.push(("after", after));
    }
    let page: Page<NoteMeta> = call.service()?.get("/notes", &query).await?;
    let after = page
      .more
      .then(|| page.items.last().map(|last| list_cursor(order, last, view == View::Shared)))
      .flatten();
    let lines = further(page.items.iter().map(note_line).collect(), after.clone());
    let out = ListOut {
      items: page.items.into_iter().map(Listed::from).collect(),
      more: page.more,
      after,
    };
    Ok(Answer::reading(lines, written(&out)?))
  }
}

/// `note_search`: the person's notes whose title or text holds what `q` asks.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_search input")]
struct SearchAsk {
  /// 1 to 200 characters: terms parted by spaces, every one standing in the note, a run in double quotes one term.
  #[schemars(length(min = 1, max = 200))]
  q: String,
  /// The views searched: `mine` and `shared` where none is given; `trash` too where asked.
  #[serde(default, rename = "in")]
  within: Option<Vec<View>>,
  /// The titles alone.
  #[serde(default)]
  title_only: Option<bool>,
  /// Epoch milliseconds: the notes changed at or after it.
  #[serde(default)]
  since: Option<i64>,
  /// `best` (the default), `changed` or `created`.
  #[serde(default)]
  sort: Option<SearchOrder>,
  /// How many rows of the same search were already read.
  #[serde(default)]
  #[schemars(range(min = 0))]
  after: Option<i64>,
  /// 1 to 50; 20 where none is given.
  #[serde(default)]
  #[schemars(range(min = 1, max = 50))]
  limit: Option<i64>,
}

/// A note a search found, with the reference every other entry names it by.
#[derive(Serialize, JsonSchema)]
struct Found {
  #[serde(flatten)]
  hit: SearchHit,
  /// `<owner>:<id>`, what `note_read` and the writing entries take as `note`.
  #[serde(rename = "ref")]
  reference: String,
}

/// What `note_search` answers.
#[derive(Serialize, JsonSchema)]
struct SearchOut {
  items: Vec<Found>,
  more: bool,
  /// Where `more` is true, what the next page is asked with as `after`.
  #[serde(skip_serializing_if = "Option::is_none")]
  after: Option<i64>,
}

pub struct NoteSearch;

crate::tool_entry!(NoteSearch);

impl Entry for NoteSearch {
  const NAME: &'static str = "note_search";

  fn schemas(&self) -> Schemas {
    schemas_of::<SearchAsk, SearchOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: SearchAsk = call.ask()?;
    let already = ask.after.unwrap_or(0);
    let mut query = vec![("q", ask.q)];
    if let Some(within) = ask.within.filter(|within| !within.is_empty()) {
      query.push(("in", within.iter().map(|view| view.word()).collect::<Vec<_>>().join(",")));
    }
    if let Some(title_only) = ask.title_only {
      query.push(("titleOnly", title_only.to_string()));
    }
    if let Some(since) = ask.since {
      query.push(("since", since.to_string()));
    }
    if let Some(sort) = ask.sort {
      query.push(("sort", written(&sort)?.as_str().unwrap_or_default().to_owned()));
    }
    query.push(("after", already.to_string()));
    if let Some(limit) = ask.limit {
      query.push(("limit", limit.to_string()));
    }
    let page: Page<SearchHit> = call.service()?.get("/notes/search", &query).await?;
    let after = page.more.then(|| already + page.items.len() as i64);
    let lines = page
      .items
      .iter()
      .map(|hit| match &hit.snippet {
        Some(snippet) => format!("{}\n  {}", note_line(&hit.meta), snippet.text),
        None => note_line(&hit.meta),
      })
      .collect();
    let out = SearchOut {
      items: page
        .items
        .into_iter()
        .map(|hit| {
          let reference = note_reference(&hit.meta.owner, &hit.meta.id);
          Found { hit, reference }
        })
        .collect(),
      more: page.more,
      after,
    };
    Ok(Answer::reading(further(lines, after.map(|after| after.to_string())), written(&out)?))
  }
}

/// `note_read`: one note with its blocks and its document.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_read input")]
struct ReadAsk {
  /// The note's reference, `<owner>:<id>`, as a list or a search answers it as `ref`.
  note: String,
  /// The person's own note where it rests in the trash.
  #[serde(default)]
  trashed: Option<bool>,
}

/// What `note_read` answers: the note as the route answers it, its reference, and its blocks in order.
#[derive(Serialize, JsonSchema)]
struct ReadOut {
  #[serde(flatten)]
  meta: NoteMeta,
  /// `<owner>:<id>`.
  #[serde(rename = "ref")]
  reference: String,
  /// Every block in the order it stands, each with the id a change names it by.
  blocks: Vec<NoteBlock>,
  /// The note's TipTap document as stored.
  doc: Value,
}

pub struct NoteRead;

crate::tool_entry!(NoteRead);

impl Entry for NoteRead {
  const NAME: &'static str = "note_read";

  fn schemas(&self) -> Schemas {
    schemas_of::<ReadAsk, ReadOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: ReadAsk = call.ask()?;
    let (owner, id) = reference_parts(&ask.note).ok_or_else(|| {
      format!("{} is no note's reference: take the ref a list or a search answers", ask.note)
    })?;
    let mut query = vec![("owner", owner.to_owned())];
    if ask.trashed.unwrap_or(false) {
      query.push(("deleted", "true".to_owned()));
    }
    let note: Note = call.service()?.get(&format!("/notes/{id}"), &query).await?;
    let found = blocks(&note.doc);
    let mut lines = vec![note_line(&note.meta)];
    lines.extend(found.iter().map(block_line));
    let out = ReadOut {
      reference: note_reference(&note.meta.owner, &note.meta.id),
      meta: note.meta,
      blocks: found,
      doc: note.doc,
    };
    Ok(Answer::reading(lines, written(&out)?))
  }
}

/// `note_folders`: the person's own folders.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "note_folders input")]
struct FoldersAsk {}

/// What `note_folders` answers.
#[derive(Serialize, JsonSchema)]
struct FoldersOut {
  items: Vec<Folder>,
}

pub struct NoteFolders;

crate::tool_entry!(NoteFolders);

impl Entry for NoteFolders {
  const NAME: &'static str = "note_folders";

  fn schemas(&self) -> Schemas {
    schemas_of::<FoldersAsk, FoldersOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let _: FoldersAsk = call.ask()?;
    let page: Page<Folder> = call.service()?.get("/folders", &[]).await?;
    let lines = page.items.iter().map(folder_line).collect::<Vec<_>>();
    Ok(Answer::reading(lines, written(&FoldersOut { items: page.items })?))
  }
}
