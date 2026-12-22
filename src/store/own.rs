//! What is an account's own: its bookmarks and its record of what it opened.

use rusqlite::{Connection, OptionalExtension, params};

use super::folders::FolderTree;
use super::{ACCESS, META, META_COLUMNS, READ_LIVE, Row, Store, found, held_by, held_meta};
use crate::doc::{block_words, parsed, unread};
use crate::model::fresh_id;
use crate::wire::{Access, Bookmark, BookmarkKind, NoteMeta, Permission};

/// How many notes an account's record of what it opened keeps.
const OPENED_KEPT: i64 = 100;

/// `owner`'s note `note` with what `account` holds of it, where the account reads it live: its own, or one
/// shared with it.
fn read_live(
  connection: &Connection,
  account: &str,
  owner: &str,
  note: &str,
) -> rusqlite::Result<Option<(Row, Access)>> {
  let Some(row) = found(connection, owner, note)?.filter(|row| row.meta.deleted_at.is_none()) else {
    return Ok(None);
  };
  if owner == account {
    return Ok(Some((row, Access::Owner)));
  }
  let permission = connection
    .prepare_cached("SELECT permission FROM members WHERE owner = ?1 AND note = ?2 AND member = ?3")?
    .query_row(params![owner, note, account], |row| row.get::<_, String>(0))
    .optional()?;
  Ok(permission.map(|word| (row, Permission::of_word(&word).access())))
}

/// A bookmark as its row holds it, the fields its kind does not name empty.
struct StoredBookmark {
  id: String,
  kind: BookmarkKind,
  owner: String,
  note: String,
  folder: String,
  block: String,
  quote: String,
  created_at: i64,
}

impl Store {
  /// A bookmark of `account`'s made, its target named by the fields its kind names, the others empty; where
  /// the account already holds one of the same target, that one stands. Answers its id and whether it was
  /// made now.
  #[allow(clippy::too_many_arguments)]
  pub fn add_bookmark(
    &self,
    account: &str,
    kind: BookmarkKind,
    owner: &str,
    note: &str,
    folder: &str,
    block: &str,
    quote: &str,
    at: i64,
  ) -> Result<(String, bool), String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let made = transaction.execute(
        "INSERT INTO bookmarks (account, id, kind, owner, note, folder, block, quote, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT DO NOTHING",
        params![account, fresh_id(), kind.word(), owner, note, folder, block, quote, at],
      )?;
      let id = transaction.query_row(
        "SELECT id FROM bookmarks WHERE account = ?1 AND kind = ?2 AND owner = ?3 AND note = ?4 \
         AND folder = ?5 AND block = ?6",
        params![account, kind.word(), owner, note, folder, block],
        |row| row.get::<_, String>(0),
      )?;
      transaction.commit()?;
      Ok((id, made == 1))
    })
  }

  /// One of `account`'s bookmarks taken off, whether it stood or not.
  pub fn delete_bookmark(&self, account: &str, id: &str) -> Result<(), String> {
    self.with(|connection| {
      connection.execute("DELETE FROM bookmarks WHERE account = ?1 AND id = ?2", params![account, id])?;
      Ok(())
    })
  }

  /// `account`'s bookmarks, first made first, each with what it names as the account reads it now: a folder
  /// of its own, or a note it reads live, a line's words read from the note's stored document. A bookmark
  /// whose folder or note the account does not read now is left out, its row standing.
  pub fn bookmarks(&self, account: &str) -> Result<Vec<Bookmark>, String> {
    self.with(|connection| {
      let stored = connection
        .prepare_cached(
          "SELECT id, kind, owner, note, folder, block, quote, created_at FROM bookmarks \
           WHERE account = ?1 ORDER BY created_at, id",
        )?
        .query_map(params![account], |row| {
          Ok(StoredBookmark {
            id: row.get(0)?,
            kind: BookmarkKind::of_word(&row.get::<_, String>(1)?),
            owner: row.get(2)?,
            note: row.get(3)?,
            folder: row.get(4)?,
            block: row.get(5)?,
            quote: row.get(6)?,
            created_at: row.get(7)?,
          })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      let tree = FolderTree::read(connection, account)?;
      let mut answered = Vec::new();
      for one in stored {
        let mut bookmark = Bookmark {
          id: one.id,
          kind: one.kind,
          created_at: one.created_at,
          folder: None,
          note: None,
          block: None,
          quote: None,
          anchored: true,
        };
        match one.kind {
          BookmarkKind::Folder => {
            let Some(folder) = tree.folders.get(&one.folder) else {
              continue;
            };
            bookmark.folder = Some(folder.clone());
          }
          BookmarkKind::Note | BookmarkKind::Line => {
            let Some((row, access)) = read_live(connection, account, &one.owner, &one.note)? else {
              continue;
            };
            if one.kind == BookmarkKind::Line {
              let words = match parsed(&row.doc) {
                Ok(doc) => block_words(&doc, &one.block),
                Err(why) => {
                  return Err(rusqlite::Error::ToSqlConversionFailure(unread(&one.note, &why).into()));
                }
              };
              bookmark.anchored = words.is_some();
              bookmark.quote = Some(words.unwrap_or(one.quote));
              bookmark.block = Some(one.block);
            }
            bookmark.note = Some(held_by(row.meta, access));
          }
        }
        answered.push(bookmark);
      }
      Ok(answered)
    })
  }

  /// That `account` opened `owner`'s note `note` at `at`; the account's oldest records past the ones kept
  /// go.
  pub fn record_opened(&self, account: &str, owner: &str, note: &str, at: i64) -> Result<(), String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      transaction.execute(
        "INSERT INTO opened (account, owner, note, opened_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (account, owner, note) DO UPDATE SET opened_at = excluded.opened_at",
        params![account, owner, note, at],
      )?;
      transaction.execute(
        "DELETE FROM opened WHERE account = ?1 AND rowid NOT IN \
         (SELECT rowid FROM opened WHERE account = ?1 ORDER BY opened_at DESC LIMIT ?2)",
        params![account, OPENED_KEPT],
      )?;
      transaction.commit()
    })
  }

  /// The notes `account` opened and reads live, newest opened first, at most `limit`, each with the moment.
  pub fn recent(&self, account: &str, limit: i64) -> Result<Vec<(NoteMeta, i64)>, String> {
    self.with(|connection| {
      let sql = format!(
        "SELECT {META}, {ACCESS}, o.opened_at FROM opened o JOIN notes n ON n.owner = o.owner AND n.id = o.note \
         LEFT JOIN members m ON m.owner = n.owner AND m.note = n.id AND m.member = ?1 \
         WHERE o.account = ?1 AND {READ_LIVE} ORDER BY o.opened_at DESC, o.owner, o.note LIMIT ?2"
      );
      connection
        .prepare(&sql)?
        .query_map(params![account, limit], |row| Ok((held_meta(row)?, row.get(META_COLUMNS + 1)?)))?
        .collect()
    })
  }
}
