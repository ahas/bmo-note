//! The notes and their images: listed, read, made, saved, trashed, purged and copied.

use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::{BESIDE_A_NOTE, META, Row, Store, found, meta_of, paged};
use crate::doc::Derived;
use crate::model::{CursorKey, ListCursor};
use crate::wire::{ListOrder, NoteMeta};

/// How a save ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
  /// The note as it stands after the save.
  Saved(NoteMeta),
  /// The note as it stands, past the version the save was made from.
  Conflict(NoteMeta),
  /// No note stands at the id, live or trashed.
  Missing,
  /// The note stands in the trash.
  Trashed,
  /// The trashed note was moved back to life.
  Restored(NoteMeta),
  /// The note stands as it stood: a restore of a live note writes nothing.
  Unchanged(NoteMeta),
}

/// How a write beside the document — an icon — ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Written {
  /// The note as it stands after the write.
  Done(NoteMeta),
  /// No note stands at the id, live or trashed.
  Missing,
  /// The note stands in the trash.
  Trashed,
}

/// How a duplicate ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Copied {
  /// The copy, made.
  Made(NoteMeta),
  /// No live note stands at the source.
  Missing,
  /// The caller already holds a note at the copy's id.
  Taken,
}

/// What a note's document says, written beside it: its search row holding its title and text, standing
/// for the document, and its links in place of the ones it held.
fn write_derived(connection: &Connection, owner: &str, note: &str, said: &Derived) -> rusqlite::Result<()> {
  connection.execute(
    "INSERT INTO texts (owner, note, title, body, indexed) VALUES (?1, ?2, ?3, ?4, 1) \
     ON CONFLICT (owner, note) DO UPDATE SET title = excluded.title, body = excluded.body, indexed = 1 \
     WHERE texts.title <> excluded.title OR texts.body <> excluded.body OR texts.indexed <> 1",
    params![owner, note, said.title, said.text],
  )?;
  connection.execute("DELETE FROM note_links WHERE owner = ?1 AND note = ?2", params![owner, note])?;
  for (to_owner, to_note) in &said.links {
    connection.execute(
      "INSERT INTO note_links (owner, note, to_owner, to_note) VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO NOTHING",
      params![owner, note, to_owner, to_note],
    )?;
  }
  Ok(())
}

/// The order a list stands in, the note standing as `n`; the shared view adds the owner to part notes of
/// one id.
pub(super) fn ordered(order: ListOrder, shared: bool) -> String {
  let owner_down = if shared { ", n.owner DESC" } else { "" };
  let owner_up = if shared { ", n.owner" } else { "" };
  match order {
    ListOrder::Changed => format!("n.changed_at DESC, n.id DESC{owner_down}"),
    ListOrder::Created => format!("n.created_at DESC, n.id DESC{owner_down}"),
    ListOrder::Title => format!("(n.title = '') ASC, n.title COLLATE NOCASE ASC, n.id ASC{owner_up}"),
  }
}

/// The clause that starts a list after `after` in `order`, its values pushed onto `given`; none where the
/// list starts at its head.
pub(super) fn walked(
  order: ListOrder,
  after: Option<&ListCursor>,
  shared: bool,
  given: &mut Vec<Box<dyn ToSql>>,
) -> String {
  let Some(after) = after else {
    return String::new();
  };
  let first = given.len() + 1;
  let owner = |given: &mut Vec<Box<dyn ToSql>>| {
    given.push(Box::new(after.owner.clone().unwrap_or_default()));
  };
  match (&after.key, order) {
    (CursorKey::Moment(moment), ListOrder::Changed | ListOrder::Created) => {
      let column = if order == ListOrder::Changed { "n.changed_at" } else { "n.created_at" };
      given.push(Box::new(*moment));
      given.push(Box::new(after.id.clone()));
      if shared {
        owner(given);
        format!("AND ({column}, n.id, n.owner) < (?{first}, ?{}, ?{})", first + 1, first + 2)
      } else {
        format!("AND ({column}, n.id) < (?{first}, ?{})", first + 1)
      }
    }
    (CursorKey::Title(title), ListOrder::Title) => {
      given.push(Box::new(title.is_empty()));
      given.push(Box::new(title.clone()));
      given.push(Box::new(after.id.clone()));
      if shared {
        owner(given);
        format!(
          "AND ((n.title = ''), n.title COLLATE NOCASE, n.id, n.owner) > (?{first}, ?{}, ?{}, ?{})",
          first + 1,
          first + 2,
          first + 3
        )
      } else {
        format!(
          "AND ((n.title = ''), n.title COLLATE NOCASE, n.id) > (?{first}, ?{}, ?{})",
          first + 1,
          first + 2
        )
      }
    }
    // A cursor read for another order walks nothing; the route reads each cursor for its own order.
    _ => String::new(),
  }
}

impl Store {
  /// The live (`deleted` false) or trashed (true) notes of one account in `order`, as one page: at most
  /// `limit` rows and whether anything stands past them. `folder` keeps the notes standing in the folder it
  /// names, or, empty, in none; none keeps every note.
  pub fn list(
    &self,
    owner: &str,
    deleted: bool,
    folder: Option<&str>,
    order: ListOrder,
    after: Option<&ListCursor>,
    limit: i64,
  ) -> Result<(Vec<NoteMeta>, bool), String> {
    self.with(|connection| {
      let live = if deleted { "n.deleted_at IS NOT NULL" } else { "n.deleted_at IS NULL" };
      let mut given: Vec<Box<dyn ToSql>> = vec![Box::new(owner.to_owned())];
      let placed = match folder {
        None => String::new(),
        Some("") => "AND n.folder IS NULL".to_owned(),
        Some(folder) => {
          given.push(Box::new(folder.to_owned()));
          format!("AND n.folder = ?{}", given.len())
        }
      };
      let live = format!("{live} {placed}");
      let walked = walked(order, after, false, &mut given);
      given.push(Box::new(limit + 1));
      let sql = format!(
        "SELECT {META} FROM notes n WHERE n.owner = ?1 AND {live} {walked} ORDER BY {} LIMIT ?{}",
        ordered(order, false),
        given.len()
      );
      let mut statement = connection.prepare(&sql)?;
      let metas = statement
        .query_map(params_from_iter(given.iter()), meta_of)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      Ok(paged(metas, limit))
    })
  }

  /// One account's note with its document, where one stands at `id` and rests in the trash or lives as
  /// `trashed` says.
  pub fn note(&self, owner: &str, id: &str, trashed: bool) -> Result<Option<Row>, String> {
    self.with(|connection| {
      Ok(found(connection, owner, id)?.filter(|row| row.meta.deleted_at.is_some() == trashed))
    })
  }

  /// The metadata of the note `note` would answer.
  pub fn meta(&self, owner: &str, id: &str, trashed: bool) -> Result<Option<NoteMeta>, String> {
    Ok(self.note(owner, id, trashed)?.map(|row| row.meta))
  }

  /// A note made, with its search row, in `folder` or in none. Answers its metadata and whether the row was
  /// made now; where the account already holds one at `id`, the note as it stands, trashed included.
  pub fn create(
    &self,
    owner: &str,
    id: &str,
    doc: &[u8],
    said: &Derived,
    folder: Option<&str>,
    at: i64,
  ) -> Result<(NoteMeta, bool), String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let changed = transaction.execute(
        "INSERT INTO notes (owner, id, title, doc, version, created_at, changed_at, deleted_at, folder) \
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5, NULL, ?6) ON CONFLICT (owner, id) DO NOTHING",
        params![owner, id, said.title, doc, at, folder],
      )?;
      if changed == 1 {
        write_derived(&transaction, owner, id, said)?;
      }
      transaction.commit()?;
      let row = found(connection, owner, id)?.expect("the row stands after the insert");
      Ok((row.meta, changed == 1))
    })
  }

  /// A save of a note: `version` is the version the writer read; a save from behind the stored one
  /// answers the note as it stands. A restore writes no document and holds no version. A document saved
  /// writes what it says beside it: its title, its search text and its links.
  pub fn save(
    &self,
    owner: &str,
    id: &str,
    doc: Option<(&[u8], &Derived)>,
    version: i64,
    restore: bool,
    at: i64,
  ) -> Result<Saved, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let Some(current) = found(&transaction, owner, id)? else {
        return Ok(Saved::Missing);
      };
      if current.meta.deleted_at.is_some() {
        if !restore {
          return Ok(Saved::Trashed);
        }
        transaction
          .execute("UPDATE notes SET deleted_at = NULL WHERE owner = ?1 AND id = ?2", params![owner, id])?;
        transaction.commit()?;
        return Ok(Saved::Restored(NoteMeta {
          deleted_at: None,
          ..current.meta
        }));
      }
      if version < current.meta.version {
        return Ok(Saved::Conflict(current.meta));
      }
      let Some((doc, said)) = doc else {
        return Ok(Saved::Unchanged(current.meta));
      };
      transaction.execute(
        "UPDATE notes SET title = ?3, doc = ?4, version = ?5, changed_at = ?6 WHERE owner = ?1 AND id = ?2",
        params![owner, id, said.title, doc, current.meta.version + 1, at],
      )?;
      write_derived(&transaction, owner, id, said)?;
      transaction.commit()?;
      let row = found(connection, owner, id)?.expect("the row stands after the save");
      Ok(Saved::Saved(row.meta))
    })
  }

  /// A live note's icon set, or cleared where `icon` is empty; the version and the moment changed stand.
  pub fn set_icon(&self, owner: &str, id: &str, icon: &str) -> Result<Written, String> {
    self.with(|connection| {
      let Some(current) = found(connection, owner, id)? else {
        return Ok(Written::Missing);
      };
      if current.meta.deleted_at.is_some() {
        return Ok(Written::Trashed);
      }
      connection
        .execute("UPDATE notes SET icon = ?3 WHERE owner = ?1 AND id = ?2", params![owner, id, icon])?;
      Ok(Written::Done(NoteMeta {
        icon: icon.to_owned(),
        ..current.meta
      }))
    })
  }

  /// A live note moved to the trash. Answers the note as it stands after, or none where none lives.
  pub fn trash(&self, owner: &str, id: &str, at: i64) -> Result<Option<NoteMeta>, String> {
    self.with(|connection| {
      connection.execute(
        "UPDATE notes SET deleted_at = ?3 WHERE owner = ?1 AND id = ?2 AND deleted_at IS NULL",
        params![owner, id, at],
      )?;
      let meta = found(connection, owner, id)?.map(|row| row.meta);
      Ok(meta.filter(|meta| meta.deleted_at.is_some()))
    })
  }

  /// A trashed note deleted for good, with its images, its link, its members, its search row, every bookmark
  /// of it and every record of opening it. Answers whether a trashed row stood and went.
  pub fn purge(&self, owner: &str, id: &str) -> Result<bool, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let changed = transaction.execute(
        "DELETE FROM notes WHERE owner = ?1 AND id = ?2 AND deleted_at IS NOT NULL",
        params![owner, id],
      )?;
      if changed == 1 {
        for table in BESIDE_A_NOTE {
          transaction
            .execute(&format!("DELETE FROM {table} WHERE owner = ?1 AND note = ?2"), params![owner, id])?;
        }
      }
      transaction.commit()?;
      Ok(changed == 1)
    })
  }

  /// A new note of `owner`'s own at `id` holding `doc`, the copy of `source_owner`'s live note `source` the
  /// caller made of its document, with what `doc` says, and the source's images and icon.
  #[allow(clippy::too_many_arguments)]
  pub fn duplicate(
    &self,
    source_owner: &str,
    source: &str,
    owner: &str,
    id: &str,
    doc: &[u8],
    said: &Derived,
    at: i64,
  ) -> Result<Copied, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let Some(original) =
        found(&transaction, source_owner, source)?.filter(|row| row.meta.deleted_at.is_none())
      else {
        return Ok(Copied::Missing);
      };
      if found(&transaction, owner, id)?.is_some() {
        return Ok(Copied::Taken);
      }
      // A copy of the account's own note stands in the source's folder; a copy of another's, in none.
      let folder = if source_owner == owner { original.meta.folder.clone() } else { None };
      transaction.execute(
        "INSERT INTO notes (owner, id, title, doc, version, created_at, changed_at, deleted_at, icon, folder) \
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5, NULL, ?6, ?7)",
        params![owner, id, said.title, doc, at, original.meta.icon, folder],
      )?;
      transaction.execute(
        "INSERT INTO blobs (owner, note, id, mime, bytes, created_at) \
         SELECT ?1, ?2, id, mime, bytes, ?3 FROM blobs WHERE owner = ?4 AND note = ?5",
        params![owner, id, at, source_owner, source],
      )?;
      write_derived(&transaction, owner, id, said)?;
      transaction.commit()?;
      let row = found(connection, owner, id)?.expect("the copy stands after the insert");
      Ok(Copied::Made(row.meta))
    })
  }

  /// One image stored with a note. An id already held keeps the bytes it was first given.
  pub fn put_blob(
    &self,
    owner: &str,
    note: &str,
    id: &str,
    mime: &str,
    bytes: &[u8],
    at: i64,
  ) -> Result<(), String> {
    self.with(|connection| {
      connection.execute(
        "INSERT INTO blobs (owner, note, id, mime, bytes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (owner, note, id) DO NOTHING",
        params![owner, note, id, mime, bytes, at],
      )?;
      Ok(())
    })
  }

  /// One account's image, by its note and id, wherever the note stands.
  pub fn blob(&self, owner: &str, note: &str, id: &str) -> Result<Option<(String, Vec<u8>)>, String> {
    self.with(|connection| {
      connection
        .prepare_cached("SELECT mime, bytes FROM blobs WHERE owner = ?1 AND note = ?2 AND id = ?3")?
        .query_row(params![owner, note, id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
    })
  }
}
