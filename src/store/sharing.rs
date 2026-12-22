//! What stands between accounts: the shared list, members, share links and backlinks.

use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::notes::{ordered, walked};
use super::{ACCESS, META, META_COLUMNS, READ_LIVE, Row, Store, held_meta, paged, row_of};
use crate::model::ListCursor;
use crate::wire::{Link, ListOrder, Member, NoteMeta, Permission};

/// A member read from a row of id-less columns: the member, the permission word and the moment shared.
fn member_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Member> {
  Ok(Member {
    user: row.get(0)?,
    permission: Permission::of_word(&row.get::<_, String>(1)?),
    shared_at: row.get(2)?,
  })
}

/// A link read from a row of its token, note, moment made and end.
fn link_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Link> {
  Ok(Link {
    token: row.get(0)?,
    note_id: row.get(1)?,
    created_at: row.get(2)?,
    expires_at: row.get(3)?,
  })
}

/// Drops the note's link where its end has passed, so a live link is the one row that stands.
fn sweep_link(connection: &Connection, owner: &str, note: &str, now: i64) -> rusqlite::Result<()> {
  connection.execute(
    "DELETE FROM links WHERE owner = ?1 AND note = ?2 AND expires_at IS NOT NULL AND expires_at <= ?3",
    params![owner, note, now],
  )?;
  Ok(())
}

/// The note's live link, its passed one swept first.
fn live_link(connection: &Connection, owner: &str, note: &str, now: i64) -> rusqlite::Result<Option<Link>> {
  sweep_link(connection, owner, note, now)?;
  connection
    .prepare_cached("SELECT token, note, created_at, expires_at FROM links WHERE owner = ?1 AND note = ?2")?
    .query_row(params![owner, note], link_of)
    .optional()
}

fn members_in(connection: &Connection, owner: &str, note: &str) -> rusqlite::Result<Vec<Member>> {
  connection
    .prepare_cached(
      "SELECT member, permission, created_at FROM members WHERE owner = ?1 AND note = ?2 \
       ORDER BY created_at, member",
    )?
    .query_map(params![owner, note], member_of)?
    .collect()
}

impl Store {
  /// The live notes other accounts share with `member` in `order`, as one page, each with the access the
  /// share gives.
  pub fn list_shared(
    &self,
    member: &str,
    order: ListOrder,
    after: Option<&ListCursor>,
    limit: i64,
  ) -> Result<(Vec<NoteMeta>, bool), String> {
    self.with(|connection| {
      let mut given: Vec<Box<dyn ToSql>> = vec![Box::new(member.to_owned())];
      let walked = walked(order, after, true, &mut given);
      given.push(Box::new(limit + 1));
      let sql = format!(
        "SELECT {META}, m.permission FROM members m JOIN notes n ON n.owner = m.owner AND n.id = m.note \
         WHERE m.member = ?1 AND n.deleted_at IS NULL {walked} ORDER BY {} LIMIT ?{}",
        ordered(order, true),
        given.len()
      );
      let mut statement = connection.prepare(&sql)?;
      let metas = statement
        .query_map(params_from_iter(given.iter()), held_meta)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      Ok(paged(metas, limit))
    })
  }

  /// The permission `member` holds of `owner`'s note, where the note lives and is shared with them.
  pub fn permission(&self, owner: &str, note: &str, member: &str) -> Result<Option<Permission>, String> {
    self.with(|connection| {
      connection
        .prepare_cached(
          "SELECT m.permission FROM members m JOIN notes n ON n.owner = m.owner AND n.id = m.note \
           WHERE m.owner = ?1 AND m.note = ?2 AND m.member = ?3 AND n.deleted_at IS NULL",
        )?
        .query_row(params![owner, note, member], |row| row.get::<_, String>(0))
        .optional()
        .map(|word| word.as_deref().map(Permission::of_word))
    })
  }

  /// Who the note is shared with, oldest share first.
  pub fn members(&self, owner: &str, note: &str) -> Result<Vec<Member>, String> {
    self.with(|connection| members_in(connection, owner, note))
  }

  /// The note shared with each of `users` at `permission`; a member already standing keeps the moment
  /// they were shared with and takes the permission. Answers the members as they now stand.
  pub fn share(
    &self,
    owner: &str,
    note: &str,
    users: &[String],
    permission: Permission,
    at: i64,
  ) -> Result<Vec<Member>, String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      for user in users {
        transaction.execute(
          "INSERT INTO members (owner, note, member, permission, created_at) VALUES (?1, ?2, ?3, ?4, ?5) \
           ON CONFLICT (owner, note, member) DO UPDATE SET permission = excluded.permission",
          params![owner, note, user, permission.word(), at],
        )?;
      }
      transaction.commit()?;
      members_in(connection, owner, note)
    })
  }

  /// One member's permission changed; none where the note is not shared with that key.
  pub fn change_member(
    &self,
    owner: &str,
    note: &str,
    member: &str,
    permission: Permission,
  ) -> Result<Option<Member>, String> {
    self.with(|connection| {
      connection.execute(
        "UPDATE members SET permission = ?4 WHERE owner = ?1 AND note = ?2 AND member = ?3",
        params![owner, note, member, permission.word()],
      )?;
      Ok(members_in(connection, owner, note)?.into_iter().find(|one| one.user == member))
    })
  }

  /// One member taken off. Answers whether they stood.
  pub fn unshare(&self, owner: &str, note: &str, member: &str) -> Result<bool, String> {
    self.with(|connection| {
      let removed = connection.execute(
        "DELETE FROM members WHERE owner = ?1 AND note = ?2 AND member = ?3",
        params![owner, note, member],
      )?;
      Ok(removed == 1)
    })
  }

  /// The note's live link at `now`.
  pub fn link(&self, owner: &str, note: &str, now: i64) -> Result<Option<Link>, String> {
    self.with(|connection| live_link(connection, owner, note, now))
  }

  /// A link made for the note under `token`, or the live one that already stands. Answers the link and
  /// whether it was made now.
  pub fn make_link(
    &self,
    owner: &str,
    note: &str,
    token: &str,
    expires_at: Option<i64>,
    now: i64,
  ) -> Result<(Link, bool), String> {
    self.with(|connection| {
      let transaction = connection.unchecked_transaction()?;
      if let Some(standing) = live_link(&transaction, owner, note, now)? {
        return Ok((standing, false));
      }
      transaction.execute(
        "INSERT INTO links (token, owner, note, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![token, owner, note, now, expires_at],
      )?;
      transaction.commit()?;
      Ok((
        Link {
          token: token.to_owned(),
          note_id: note.to_owned(),
          created_at: now,
          expires_at,
        },
        true,
      ))
    })
  }

  /// The note's link ended. Answers whether one stood.
  pub fn end_link(&self, owner: &str, note: &str) -> Result<bool, String> {
    self.with(|connection| {
      connection.execute(
        "DELETE FROM related_links WHERE token IN (SELECT token FROM links WHERE owner = ?1 AND note = ?2)",
        params![owner, note],
      )?;
      let ended =
        connection.execute("DELETE FROM links WHERE owner = ?1 AND note = ?2", params![owner, note])?;
      Ok(ended == 1)
    })
  }

  /// Whether the link's own relation was written to the account service.
  pub fn link_related(&self, token: &str) -> Result<bool, String> {
    self.with(|connection| {
      connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM related_links WHERE token = ?1)",
        params![token],
        |row| row.get(0),
      )
    })
  }

  /// The link marked as one whose relation was written.
  pub fn mark_related(&self, token: &str) -> Result<(), String> {
    self.with(|connection| {
      connection.execute("INSERT OR IGNORE INTO related_links (token) VALUES (?1)", params![token])?;
      Ok(())
    })
  }

  /// The live note a live link's token opens at `now`, with the link's end.
  pub fn opened(&self, token: &str, now: i64) -> Result<Option<(Row, Option<i64>)>, String> {
    self.with(|connection| {
      let sql = format!(
        "SELECT {META}, n.doc, l.expires_at FROM links l JOIN notes n ON n.owner = l.owner AND n.id = l.note \
         WHERE l.token = ?1 AND n.deleted_at IS NULL AND (l.expires_at IS NULL OR l.expires_at > ?2)"
      );
      connection
        .prepare_cached(&sql)?
        .query_row(params![token, now], |row| Ok((row_of(row)?, row.get(META_COLUMNS + 1)?)))
        .optional()
    })
  }

  /// The notes `account` reads live whose documents link to `owner`'s note `note`, newest changed first,
  /// the note itself left out.
  pub fn backlinks(&self, account: &str, owner: &str, note: &str) -> Result<Vec<NoteMeta>, String> {
    self.with(|connection| {
      let sql = format!(
        "SELECT {META}, {ACCESS} FROM note_links l JOIN notes n ON n.owner = l.owner AND n.id = l.note \
         LEFT JOIN members m ON m.owner = n.owner AND m.note = n.id AND m.member = ?1 \
         WHERE l.to_owner = ?2 AND l.to_note = ?3 AND NOT (n.owner = ?2 AND n.id = ?3) AND {READ_LIVE} \
         ORDER BY n.changed_at DESC, n.owner, n.id"
      );
      connection.prepare(&sql)?.query_map(params![account, owner, note], held_meta)?.collect()
    })
  }
}
