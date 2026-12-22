//! The unit's own store (`docs/design.md`, 「Storage」): one SQLite file — every note of every account with
//! its document, every note's images, share link and members, every note's search text and the full-text
//! index over it, its links and its comment threads, each account's folders, bookmarks and record of what it
//! opened, and each converted note's former document. The service's truth stands here; what a document says is derived
//! from it in the same transaction that writes it.

mod comments;
mod folders;
mod notes;
mod own;
mod search;
mod sharing;

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};

use crate::doc::parsed;
use crate::wire::{Access, NoteMeta, Permission};

pub use folders::{FOLDER_LEVELS, Filed};
pub use notes::{Copied, Saved, Written};
pub use search::{Found, Search, Views};

/// The store's schema at 1.0.0, whole: every table, index and trigger, each made where it does not stand
/// (`docs/design.md`, 「Storage」).
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS notes (
  owner TEXT NOT NULL,
  id TEXT NOT NULL,
  title TEXT NOT NULL,
  doc BLOB NOT NULL,
  version INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  changed_at INTEGER NOT NULL,
  deleted_at INTEGER,
  icon TEXT NOT NULL DEFAULT '', folder TEXT,
  PRIMARY KEY (owner, id)
);
CREATE INDEX IF NOT EXISTS notes_changed ON notes (owner, deleted_at, changed_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS notes_folder ON notes (owner, folder);
CREATE TABLE IF NOT EXISTS blobs (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  id TEXT NOT NULL,
  mime TEXT NOT NULL,
  bytes BLOB NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (owner, note, id)
);
CREATE TABLE IF NOT EXISTS links (
  token TEXT NOT NULL PRIMARY KEY,
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS links_note ON links (owner, note);
CREATE TABLE IF NOT EXISTS related_links (
  token TEXT NOT NULL PRIMARY KEY
);
CREATE TABLE IF NOT EXISTS members (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  member TEXT NOT NULL,
  permission TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (owner, note, member)
);
CREATE INDEX IF NOT EXISTS members_member ON members (member);
CREATE TABLE IF NOT EXISTS texts (
  row INTEGER PRIMARY KEY,
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  title TEXT NOT NULL,
  body TEXT NOT NULL DEFAULT '',
  indexed INTEGER NOT NULL DEFAULT 0,
  UNIQUE (owner, note)
);
CREATE VIRTUAL TABLE IF NOT EXISTS texts_index USING fts5(
  title, body, content = 'texts', content_rowid = 'row', tokenize = 'trigram'
);
CREATE TRIGGER IF NOT EXISTS texts_added AFTER INSERT ON texts BEGIN
  INSERT INTO texts_index (rowid, title, body) VALUES (new.row, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS texts_removed AFTER DELETE ON texts BEGIN
  INSERT INTO texts_index (texts_index, rowid, title, body) VALUES ('delete', old.row, old.title, old.body);
END;
CREATE TRIGGER IF NOT EXISTS texts_changed AFTER UPDATE ON texts BEGIN
  INSERT INTO texts_index (texts_index, rowid, title, body) VALUES ('delete', old.row, old.title, old.body);
  INSERT INTO texts_index (rowid, title, body) VALUES (new.row, new.title, new.body);
END;
CREATE TABLE IF NOT EXISTS folders (
  owner TEXT NOT NULL,
  id TEXT NOT NULL,
  parent TEXT,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (owner, id)
);
CREATE TABLE IF NOT EXISTS bookmarks (
  account TEXT NOT NULL,
  id TEXT NOT NULL,
  kind TEXT NOT NULL,
  owner TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  folder TEXT NOT NULL DEFAULT '',
  block TEXT NOT NULL DEFAULT '',
  quote TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  PRIMARY KEY (account, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS bookmarks_target ON bookmarks (account, kind, owner, note, folder, block);
CREATE INDEX IF NOT EXISTS bookmarks_note ON bookmarks (owner, note);
CREATE TABLE IF NOT EXISTS opened (
  account TEXT NOT NULL,
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  opened_at INTEGER NOT NULL,
  PRIMARY KEY (account, owner, note)
);
CREATE INDEX IF NOT EXISTS opened_latest ON opened (account, opened_at DESC);
CREATE INDEX IF NOT EXISTS opened_note ON opened (owner, note);
CREATE TABLE IF NOT EXISTS note_links (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  to_owner TEXT NOT NULL,
  to_note TEXT NOT NULL,
  PRIMARY KEY (owner, note, to_owner, to_note)
);
CREATE INDEX IF NOT EXISTS note_links_to ON note_links (to_owner, to_note);
CREATE TABLE IF NOT EXISTS threads (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  id TEXT NOT NULL,
  quote TEXT NOT NULL,
  author TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  resolved_at INTEGER,
  resolved_by TEXT,
  PRIMARY KEY (owner, note, id)
);
CREATE TABLE IF NOT EXISTS comments (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  thread TEXT NOT NULL,
  id TEXT NOT NULL,
  author TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (owner, note, id)
);
CREATE INDEX IF NOT EXISTS comments_thread ON comments (owner, note, thread, created_at);
CREATE TABLE IF NOT EXISTS legacy_docs (
  owner TEXT NOT NULL,
  note TEXT NOT NULL,
  doc BLOB NOT NULL,
  migrated_at INTEGER NOT NULL,
  PRIMARY KEY (owner, note)
);
";

/// What the store keeps of one account (docs/api.md, 「Removing an account」).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct AccountHeld {
  pub notes: i64,
  pub folders: i64,
  pub member_shares: i64,
  pub bookmarks: i64,
  pub opened: i64,
}

// What an account holds, and the notes it owns.
fn held_of(connection: &Connection, account: &str) -> rusqlite::Result<(AccountHeld, Vec<String>)> {
  let count = |sql: &str| connection.query_row(sql, params![account], |row| row.get::<_, i64>(0));
  let held = AccountHeld {
    notes: count("SELECT COUNT(*) FROM notes WHERE owner = ?1")?,
    folders: count("SELECT COUNT(*) FROM folders WHERE owner = ?1")?,
    member_shares: count("SELECT COUNT(*) FROM members WHERE member = ?1")?,
    bookmarks: count("SELECT COUNT(*) FROM bookmarks WHERE account = ?1")?,
    opened: count("SELECT COUNT(*) FROM opened WHERE account = ?1")?,
  };
  let mut statement = connection.prepare("SELECT id FROM notes WHERE owner = ?1 ORDER BY id")?;
  let notes = statement
    .query_map(params![account], |row| row.get::<_, String>(0))?
    .collect::<Result<_, _>>()?;
  Ok((held, notes))
}

/// The tables a purge empties of the note beside its own row, each keyed by `owner` and `note`.
const BESIDE_A_NOTE: [&str; 10] = [
  "blobs",
  "links",
  "members",
  "texts",
  "bookmarks",
  "opened",
  "note_links",
  "threads",
  "comments",
  "legacy_docs",
];

/// A note's metadata as every read selects it, the note standing as `n`: id, owner, title, version, the two
/// moments, the document's length, the trash mark, the icon and the folder.
const META: &str = "n.id, n.owner, n.title, n.version, n.created_at, n.changed_at, length(n.doc), n.deleted_at, \
  n.icon, n.folder";

/// How many columns `META` selects; what a read selects after them starts here.
const META_COLUMNS: usize = 10;

/// What a caller holds of a note it reads beside its own: `owner` for its own, the member's permission
/// otherwise; the note's member row for the caller standing as `m`, the caller bound as `?1`.
const ACCESS: &str = "CASE WHEN n.owner = ?1 THEN 'owner' ELSE m.permission END";

/// The notes a caller reads live, beside its own: the note standing as `n`, its member row for the caller
/// as `m`, the caller bound as `?1`.
const READ_LIVE: &str = "n.deleted_at IS NULL AND (n.owner = ?1 OR m.member IS NOT NULL)";

/// A note as the store reads one, with its document.
#[derive(Clone, Debug)]
pub struct Row {
  pub meta: NoteMeta,
  pub doc: Vec<u8>,
}

impl Row {
  pub fn meta(&self) -> NoteMeta {
    self.meta.clone()
  }
}

/// The store, one SQLite file.
#[derive(Clone)]
pub struct Store {
  connection: Arc<Mutex<Connection>>,
  /// How many notes held a document of another format as the store opened.
  foreign: usize,
}

impl Store {
  /// The store at `path`, its folder and its tables made where they do not stand (`docs/design.md`,
  /// 「Storage」).
  pub fn open(path: &Path) -> Result<Self, String> {
    if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
      std::fs::create_dir_all(folder).map_err(|why| format!("{}: {why}", folder.display()))?;
    }
    let connection = Connection::open(path).map_err(|why| format!("{}: {why}", path.display()))?;
    connection.pragma_update(None, "journal_mode", "WAL").map_err(|why| why.to_string())?;
    connection.pragma_update(None, "busy_timeout", 5000).map_err(|why| why.to_string())?;
    let foreign = settle(&connection).map_err(|why| format!("{}: {why}", path.display()))?;
    Ok(Self {
      connection: Arc::new(Mutex::new(connection)),
      foreign,
    })
  }

  /// How many notes held a document not of the editor's format as the store opened: documents the earlier
  /// editor wrote that the migration has not converted (`docs/design.md`, 「What a note is」).
  pub fn foreign_documents(&self) -> usize {
    self.foreign
  }

  fn with<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
    let connection = self.connection.lock().map_err(|_| "the store's lock is poisoned".to_owned())?;
    work(&connection).map_err(|why| format!("the store: {why}"))
  }

  /// What the store keeps of `account`, as its removal counts and takes it (docs/api.md, 「Removing an account」),
  /// with the notes it owns, each with the accounts it is shared with.
  pub fn account_held(&self, account: &str) -> Result<(AccountHeld, Vec<String>), String> {
    self.with(|connection| held_of(connection, account))
  }

  /// Everything the store keeps of `account` taken in one transaction: its notes purged whole, its folders,
  /// its member shares, its bookmarks and its records of opening. Answers what it took.
  pub fn remove_account(&self, account: &str) -> Result<AccountHeld, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let (held, _) = held_of(&transaction, account)?;
      for table in BESIDE_A_NOTE {
        transaction.execute(&format!("DELETE FROM {table} WHERE owner = ?1"), params![account])?;
      }
      transaction.execute("DELETE FROM notes WHERE owner = ?1", params![account])?;
      transaction.execute("DELETE FROM folders WHERE owner = ?1", params![account])?;
      transaction.execute("DELETE FROM members WHERE member = ?1", params![account])?;
      transaction.execute("DELETE FROM bookmarks WHERE account = ?1", params![account])?;
      transaction.execute("DELETE FROM opened WHERE account = ?1", params![account])?;
      transaction.commit()?;
      Ok(held)
    })
  }
}

/// The schema made where it does not stand, which changes nothing in a store that holds it already, and a store
/// from a release before 1.0.0 short of its last refused and left as it stands: one still keeping favourites in a
/// table of their own, or whose notes lack an icon or a folder. Answers how many notes hold a document not of
/// the editor's format, which are left as they stand.
fn settle(connection: &Connection) -> Result<usize, String> {
  let older = connection
    .query_row(
      "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'pins') \
       OR (EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'notes') \
         AND (SELECT count(*) FROM pragma_table_info('notes') WHERE name IN ('icon', 'folder')) < 2)",
      [],
      |row| row.get::<_, bool>(0),
    )
    .map_err(|why| why.to_string())?;
  if older {
    return Err(
      "the store is from a release before 1.0.0 short of its last; that release brings it up first"
        .to_owned(),
    );
  }
  counted(connection).map_err(|why| why.to_string())
}

fn counted(connection: &Connection) -> rusqlite::Result<usize> {
  connection.execute_batch(SCHEMA)?;
  let foreign = connection
    .prepare("SELECT doc FROM notes")?
    .query_map([], |row| row.get::<_, Vec<u8>>(0))?
    .collect::<rusqlite::Result<Vec<_>>>()?
    .iter()
    .filter(|bytes| parsed(bytes).is_err())
    .count();
  Ok(foreign)
}

/// A page of rows read one past `limit`: the rows and whether anything stands past them.
fn paged<T>(mut rows: Vec<T>, limit: i64) -> (Vec<T>, bool) {
  let more = rows.len() > limit as usize;
  rows.truncate(limit as usize);
  (rows, more)
}

/// The note at an id, document and all: one note is at most the cap, so reads carry it.
fn found(connection: &Connection, owner: &str, id: &str) -> rusqlite::Result<Option<Row>> {
  connection
    .prepare_cached(&format!("SELECT {META}, n.doc FROM notes n WHERE n.owner = ?1 AND n.id = ?2"))?
    .query_row(params![owner, id], row_of)
    .optional()
}

/// A note row read with its metadata first and its document after it.
fn row_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
  Ok(Row {
    meta: meta_of(row)?,
    doc: row.get(META_COLUMNS)?,
  })
}

/// A note's metadata read from a row whose first columns are `META`; the owner's own access.
fn meta_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteMeta> {
  Ok(NoteMeta {
    id: row.get(0)?,
    owner: row.get(1)?,
    title: row.get(2)?,
    version: row.get(3)?,
    created_at: row.get(4)?,
    changed_at: row.get(5)?,
    size: row.get(6)?,
    deleted_at: row.get(7)?,
    access: Access::Owner,
    icon: row.get(8)?,
    folder: row.get(9)?,
  })
}

/// A note's metadata read from a row of `META` and, after it, the word of what the caller holds: `owner`,
/// or a member's permission.
fn held_meta(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteMeta> {
  let word: String = row.get(META_COLUMNS)?;
  let access = if word == "owner" { Access::Owner } else { Permission::of_word(&word).access() };
  Ok(held_by(meta_of(row)?, access))
}

/// A note's metadata as a caller holding `access` reads it: a member is told nothing of the owner's folders.
pub fn held_by(meta: NoteMeta, access: Access) -> NoteMeta {
  let folder = if access == Access::Owner { meta.folder } else { None };
  NoteMeta {
    access,
    folder,
    ..meta
  }
}
