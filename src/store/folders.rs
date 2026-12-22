//! Each account's folders and the places notes take among them.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, found};
use crate::wire::{Folder, NoteMeta};

/// How many levels folders stand in, the top one first.
pub const FOLDER_LEVELS: usize = 8;

/// How a write of a folder, or of a note's place among the folders, ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Filed<T> {
  /// What stands after the write, and whether it was made now.
  Done(T, bool),
  /// No folder or note stands at the id the write names.
  Missing,
  /// The folder it would stand in is not one of the account's.
  NoFolder,
  /// The folder would stand under itself or under a folder it holds.
  Cycle,
  /// The folder, or the deepest one it holds, would stand past the last level.
  TooDeep,
}

/// One account's folders, read whole: few enough that a move is checked against all of them.
pub(super) struct FolderTree {
  pub(super) folders: HashMap<String, Folder>,
}

impl FolderTree {
  pub(super) fn read(connection: &Connection, owner: &str) -> rusqlite::Result<Self> {
    let folders = folders_of(connection, owner)?
      .into_iter()
      .map(|folder| (folder.id.clone(), folder))
      .collect();
    Ok(Self { folders })
  }

  /// The level a folder stands at, 1 at the top; a parent that does not stand ends the walk.
  fn level(&self, id: &str) -> usize {
    let mut level = 0;
    let mut at = Some(id);
    while let Some(id) = at {
      let Some(folder) = self.folders.get(id) else {
        break;
      };
      level += 1;
      if level > self.folders.len() {
        break;
      }
      at = folder.parent.as_deref();
    }
    level
  }

  /// Whether `held` is `folder` itself or stands anywhere inside it.
  fn holds(&self, folder: &str, held: &str) -> bool {
    let mut at = Some(held);
    let mut steps = 0;
    while let Some(id) = at {
      if id == folder {
        return true;
      }
      steps += 1;
      if steps > self.folders.len() {
        return false;
      }
      at = self.folders.get(id).and_then(|one| one.parent.as_deref());
    }
    false
  }

  /// How many levels a folder and the folders inside it take, 1 for one holding none.
  fn height(&self, id: &str) -> usize {
    self
      .folders
      .values()
      .filter(|folder| self.holds(id, &folder.id))
      .map(|folder| self.level(&folder.id))
      .max()
      .map_or(1, |deepest| deepest + 1 - self.level(id))
  }
}

/// The account's folders, by name without regard to case, then by id.
fn folders_of(connection: &Connection, owner: &str) -> rusqlite::Result<Vec<Folder>> {
  connection
    .prepare_cached(
      "SELECT id, parent, name, created_at FROM folders WHERE owner = ?1 ORDER BY name COLLATE NOCASE, id",
    )?
    .query_map(params![owner], |row| {
      Ok(Folder {
        id: row.get(0)?,
        parent: row.get(1)?,
        name: row.get(2)?,
        created_at: row.get(3)?,
      })
    })?
    .collect()
}

impl Store {
  /// The account's folders, by name without regard to case, then by id.
  pub fn folders(&self, owner: &str) -> Result<Vec<Folder>, String> {
    self.with(|connection| folders_of(connection, owner))
  }

  /// A folder made under `parent`, or at the top. Where the account already holds one at `id`, the folder
  /// as it stands.
  pub fn make_folder(
    &self,
    owner: &str,
    id: &str,
    name: &str,
    parent: Option<&str>,
    at: i64,
  ) -> Result<Filed<Folder>, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let tree = FolderTree::read(&transaction, owner)?;
      if let Some(standing) = tree.folders.get(id) {
        return Ok(Filed::Done(standing.clone(), false));
      }
      if let Some(parent) = parent {
        if !tree.folders.contains_key(parent) {
          return Ok(Filed::NoFolder);
        }
        if tree.level(parent) + 1 > FOLDER_LEVELS {
          return Ok(Filed::TooDeep);
        }
      }
      transaction.execute(
        "INSERT INTO folders (owner, id, parent, name, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![owner, id, parent, name, at],
      )?;
      transaction.commit()?;
      Ok(Filed::Done(
        Folder {
          id: id.to_owned(),
          parent: parent.map(str::to_owned),
          name: name.to_owned(),
          created_at: at,
        },
        true,
      ))
    })
  }

  /// A folder renamed where `name` is given, and moved under the folder `parent` names where it is given —
  /// to the top for none.
  pub fn change_folder(
    &self,
    owner: &str,
    id: &str,
    name: Option<&str>,
    parent: Option<Option<&str>>,
  ) -> Result<Filed<Folder>, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let tree = FolderTree::read(&transaction, owner)?;
      let Some(standing) = tree.folders.get(id).cloned() else {
        return Ok(Filed::Missing);
      };
      let parent = match parent {
        None => standing.parent.clone(),
        Some(None) => None,
        Some(Some(parent)) => {
          if !tree.folders.contains_key(parent) {
            return Ok(Filed::NoFolder);
          }
          if tree.holds(id, parent) {
            return Ok(Filed::Cycle);
          }
          if tree.level(parent) + tree.height(id) > FOLDER_LEVELS {
            return Ok(Filed::TooDeep);
          }
          Some(parent.to_owned())
        }
      };
      let name = name.unwrap_or(&standing.name).to_owned();
      transaction.execute(
        "UPDATE folders SET name = ?3, parent = ?4 WHERE owner = ?1 AND id = ?2",
        params![owner, id, name, parent],
      )?;
      transaction.commit()?;
      Ok(Filed::Done(
        Folder {
          name,
          parent,
          ..standing
        },
        false,
      ))
    })
  }

  /// A folder deleted: its notes, live and trashed, and the folders it holds move up into the folder it
  /// stood in, or to the top, and its bookmarks go. Answers whether it stood.
  pub fn delete_folder(&self, owner: &str, id: &str) -> Result<bool, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let Some(parent) = transaction
        .prepare_cached("SELECT parent FROM folders WHERE owner = ?1 AND id = ?2")?
        .query_row(params![owner, id], |row| row.get::<_, Option<String>>(0))
        .optional()?
      else {
        return Ok(false);
      };
      transaction.execute(
        "UPDATE notes SET folder = ?3 WHERE owner = ?1 AND folder = ?2",
        params![owner, id, parent],
      )?;
      transaction.execute(
        "UPDATE folders SET parent = ?3 WHERE owner = ?1 AND parent = ?2",
        params![owner, id, parent],
      )?;
      transaction.execute(
        "DELETE FROM bookmarks WHERE account = ?1 AND kind = 'folder' AND folder = ?2",
        params![owner, id],
      )?;
      transaction.execute("DELETE FROM folders WHERE owner = ?1 AND id = ?2", params![owner, id])?;
      transaction.commit()?;
      Ok(true)
    })
  }

  /// One of the account's notes, live or trashed, moved into `folder`, or into none; nothing else of it is
  /// written.
  pub fn file_note(&self, owner: &str, id: &str, folder: Option<&str>) -> Result<Filed<NoteMeta>, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let Some(current) = found(&transaction, owner, id)? else {
        return Ok(Filed::Missing);
      };
      if let Some(folder) = folder
        && !FolderTree::read(&transaction, owner)?.folders.contains_key(folder)
      {
        return Ok(Filed::NoFolder);
      }
      transaction
        .execute("UPDATE notes SET folder = ?3 WHERE owner = ?1 AND id = ?2", params![owner, id, folder])?;
      transaction.commit()?;
      Ok(Filed::Done(
        NoteMeta {
          folder: folder.map(str::to_owned),
          ..current.meta
        },
        false,
      ))
    })
  }

  /// Whether the account holds a folder at `id`.
  pub fn has_folder(&self, owner: &str, id: &str) -> Result<bool, String> {
    self.with(|connection| {
      connection
        .prepare_cached("SELECT 1 FROM folders WHERE owner = ?1 AND id = ?2")?
        .query_row(params![owner, id], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
    })
  }
}
