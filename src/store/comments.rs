//! The comment threads of a note.

use rusqlite::{Connection, OptionalExtension, params};

use super::Store;
use crate::model::fresh_id;
use crate::wire::{Comment, Thread};

/// A thread read from a row of its id, quote, author, moment made and resolution, with no comments yet.
fn thread_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Thread> {
  Ok(Thread {
    id: row.get(0)?,
    quote: row.get(1)?,
    author: row.get(2)?,
    created_at: row.get(3)?,
    resolved_at: row.get(4)?,
    resolved_by: row.get(5)?,
    anchored: false,
    mine: false,
    comments: Vec::new(),
  })
}

/// A comment read from a row whose columns from `at` are its id, author, words and moment.
fn comment_of(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Comment> {
  Ok(Comment {
    id: row.get(at)?,
    author: row.get(at + 1)?,
    body: row.get(at + 2)?,
    created_at: row.get(at + 3)?,
    mine: false,
  })
}

/// One thread of a note with its comments, its anchoring left to the caller.
fn thread_in(
  connection: &Connection,
  owner: &str,
  note: &str,
  id: &str,
) -> rusqlite::Result<Option<Thread>> {
  let Some(mut thread) = connection
    .prepare_cached(
      "SELECT id, quote, author, created_at, resolved_at, resolved_by FROM threads \
       WHERE owner = ?1 AND note = ?2 AND id = ?3",
    )?
    .query_row(params![owner, note, id], thread_of)
    .optional()?
  else {
    return Ok(None);
  };
  thread.comments = connection
    .prepare_cached(
      "SELECT id, author, body, created_at FROM comments WHERE owner = ?1 AND note = ?2 AND thread = ?3 \
       ORDER BY created_at, id",
    )?
    .query_map(params![owner, note, id], |row| comment_of(row, 0))?
    .collect::<rusqlite::Result<Vec<_>>>()?;
  Ok(Some(thread))
}

impl Store {
  /// The note's threads, oldest first, each with its comments oldest first; `anchored` marks the ones the
  /// note's document carries a mark of.
  pub fn threads(
    &self,
    owner: &str,
    note: &str,
    anchored: &dyn Fn(&str) -> bool,
  ) -> Result<Vec<Thread>, String> {
    self.with(|connection| {
      let mut threads = connection
        .prepare_cached(
          "SELECT id, quote, author, created_at, resolved_at, resolved_by FROM threads \
           WHERE owner = ?1 AND note = ?2 ORDER BY created_at, id",
        )?
        .query_map(params![owner, note], thread_of)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      let mut statement = connection.prepare_cached(
        "SELECT thread, id, author, body, created_at FROM comments WHERE owner = ?1 AND note = ?2 \
         ORDER BY created_at, id",
      )?;
      let comments = statement
        .query_map(params![owner, note], |row| Ok((row.get::<_, String>(0)?, comment_of(row, 1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      for thread in &mut threads {
        thread.anchored = anchored(&thread.id);
        thread.comments = comments
          .iter()
          .filter(|(of, _)| *of == thread.id)
          .map(|(_, comment)| comment.clone())
          .collect();
      }
      Ok(threads)
    })
  }

  /// One thread of the note with its comments, where it stands.
  pub fn thread(&self, owner: &str, note: &str, id: &str) -> Result<Option<Thread>, String> {
    self.with(|connection| thread_in(connection, owner, note, id))
  }

  /// A thread started on the note with its first comment; where one stands at `id`, that thread as it
  /// stands. Answers the thread and whether it was made now.
  #[allow(clippy::too_many_arguments)]
  pub fn start_thread(
    &self,
    owner: &str,
    note: &str,
    id: &str,
    quote: &str,
    author: &str,
    body: &str,
    at: i64,
  ) -> Result<(Thread, bool), String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let made = transaction.execute(
        "INSERT INTO threads (owner, note, id, quote, author, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (owner, note, id) DO NOTHING",
        params![owner, note, id, quote, author, at],
      )? == 1;
      if made {
        transaction.execute(
          "INSERT INTO comments (owner, note, thread, id, author, body, created_at) \
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
          params![owner, note, id, fresh_id(), author, body, at],
        )?;
      }
      transaction.commit()?;
      let thread = thread_in(connection, owner, note, id)?.expect("the thread stands after the insert");
      Ok((thread, made))
    })
  }

  /// A reply under a thread of the note; none where the thread does not stand.
  pub fn reply(
    &self,
    owner: &str,
    note: &str,
    thread: &str,
    author: &str,
    body: &str,
    at: i64,
  ) -> Result<Option<Comment>, String> {
    self.with(|connection| {
      if thread_in(connection, owner, note, thread)?.is_none() {
        return Ok(None);
      }
      let comment = Comment {
        id: fresh_id(),
        author: author.to_owned(),
        body: body.to_owned(),
        created_at: at,
        mine: true,
      };
      connection.execute(
        "INSERT INTO comments (owner, note, thread, id, author, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![owner, note, thread, comment.id, author, body, at],
      )?;
      Ok(Some(comment))
    })
  }

  /// A thread resolved by `by` at `at`, or reopened; none where it does not stand.
  pub fn resolve(
    &self,
    owner: &str,
    note: &str,
    thread: &str,
    resolved: bool,
    by: &str,
    at: i64,
  ) -> Result<Option<Thread>, String> {
    self.with(|connection| {
      let (moment, who) = if resolved { (Some(at), Some(by)) } else { (None, None) };
      connection.execute(
        "UPDATE threads SET resolved_at = ?4, resolved_by = ?5 WHERE owner = ?1 AND note = ?2 AND id = ?3",
        params![owner, note, thread, moment, who],
      )?;
      thread_in(connection, owner, note, thread)
    })
  }

  /// A thread deleted whole with its comments. Answers whether it stood.
  pub fn delete_thread(&self, owner: &str, note: &str, thread: &str) -> Result<bool, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let gone = transaction.execute(
        "DELETE FROM threads WHERE owner = ?1 AND note = ?2 AND id = ?3",
        params![owner, note, thread],
      )?;
      transaction.execute(
        "DELETE FROM comments WHERE owner = ?1 AND note = ?2 AND thread = ?3",
        params![owner, note, thread],
      )?;
      transaction.commit()?;
      Ok(gone == 1)
    })
  }

  /// One comment of a thread deleted, and the thread with it where it was the last. Answers whether it
  /// stood.
  pub fn delete_comment(
    &self,
    owner: &str,
    note: &str,
    thread: &str,
    comment: &str,
  ) -> Result<bool, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      let gone = transaction.execute(
        "DELETE FROM comments WHERE owner = ?1 AND note = ?2 AND thread = ?3 AND id = ?4",
        params![owner, note, thread, comment],
      )?;
      transaction.execute(
        "DELETE FROM threads WHERE owner = ?1 AND note = ?2 AND id = ?3 AND NOT EXISTS \
         (SELECT 1 FROM comments c WHERE c.owner = ?1 AND c.note = ?2 AND c.thread = ?3)",
        params![owner, note, thread],
      )?;
      transaction.commit()?;
      Ok(gone == 1)
    })
  }
}
