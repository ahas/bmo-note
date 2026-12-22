//! The search over the notes a caller reads.

use rusqlite::params_from_iter;
use rusqlite::types::ToSql;

use super::{ACCESS, META, META_COLUMNS, Store, held_meta, paged};
use crate::wire::{NoteMeta, SearchOrder};

/// The views a search reads (`docs/api.md`, 「Search」).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Views {
  pub mine: bool,
  pub shared: bool,
  pub trash: bool,
}

/// A search as the store runs it: the account it answers for, what it matches and how it is ordered.
#[derive(Clone, Debug)]
pub struct Search {
  pub account: String,
  pub views: Views,
  /// The full-text query of the terms the index reads; none where every term is too short for it.
  pub index_query: Option<String>,
  /// The terms too short for the index, each matched as a substring.
  pub short_terms: Vec<String>,
  pub title_only: bool,
  pub since: Option<i64>,
  pub order: SearchOrder,
  /// The moment a recent change is counted from.
  pub recent_since: i64,
  pub offset: i64,
  pub limit: i64,
}

/// A note a search found, with the words its hits are read from.
#[derive(Clone, Debug)]
pub struct Found {
  pub meta: NoteMeta,
  pub title: String,
  pub body: String,
}

impl Store {
  /// The notes a search finds, as one page, with whether anything stands past it. The access clause is
  /// laid on the notes and never on the index: the index decides only what matches.
  pub fn search(&self, search: &Search) -> Result<(Vec<Found>, bool), String> {
    self.with(|connection| {
      let mut given: Vec<Box<dyn ToSql>> = vec![Box::new(search.account.clone())];
      let mut views = Vec::new();
      if search.views.mine {
        views.push("(n.owner = ?1 AND n.deleted_at IS NULL)");
      }
      if search.views.shared {
        views.push("(n.owner <> ?1 AND n.deleted_at IS NULL AND m.member IS NOT NULL)");
      }
      if search.views.trash {
        views.push("(n.owner = ?1 AND n.deleted_at IS NOT NULL)");
      }
      let views = if views.is_empty() { "0".to_owned() } else { views.join(" OR ") };
      let mut clauses = vec![format!("({views})")];
      let indexed = search.index_query.is_some();
      if let Some(query) = &search.index_query {
        given.push(Box::new(query.clone()));
        clauses.push(format!("texts_index MATCH ?{}", given.len()));
      }
      // A short term stands in the title alone where nothing else is searched for, else in either.
      let titles_alone = search.title_only || !indexed;
      for term in &search.short_terms {
        given.push(Box::new(term.clone()));
        let at = given.len();
        clauses.push(if titles_alone {
          format!("instr(lower(t.title), lower(?{at})) > 0")
        } else {
          format!("(instr(lower(t.title), lower(?{at})) > 0 OR instr(lower(t.body), lower(?{at})) > 0)")
        });
      }
      if let Some(since) = search.since {
        given.push(Box::new(since));
        clauses.push(format!("n.changed_at >= ?{}", given.len()));
      }
      let order = match search.order {
        SearchOrder::Best if indexed => {
          given.push(Box::new(search.recent_since));
          format!(
            "bm25(texts_index, 10.0, 1.0) * (CASE WHEN n.changed_at >= ?{} THEN 2.0 ELSE 1.0 END), \
             n.changed_at DESC, n.owner, n.id",
            given.len()
          )
        }
        SearchOrder::Best | SearchOrder::Changed => "n.changed_at DESC, n.owner, n.id".to_owned(),
        SearchOrder::Created => "n.created_at DESC, n.owner, n.id".to_owned(),
      };
      given.push(Box::new(search.limit + 1));
      let limit_at = given.len();
      given.push(Box::new(search.offset));
      let offset_at = given.len();
      let index = if indexed { "JOIN texts_index ON texts_index.rowid = t.row" } else { "" };
      let sql = format!(
        "SELECT {META}, {ACCESS}, t.title, t.body FROM notes n \
         JOIN texts t ON t.owner = n.owner AND t.note = n.id {index} \
         LEFT JOIN members m ON m.owner = n.owner AND m.note = n.id AND m.member = ?1 \
         WHERE {} ORDER BY {order} LIMIT ?{limit_at} OFFSET ?{offset_at}",
        clauses.join(" AND ")
      );
      let mut statement = connection.prepare(&sql)?;
      let found = statement
        .query_map(params_from_iter(given.iter()), |row| {
          Ok(Found {
            meta: held_meta(row)?,
            title: row.get(META_COLUMNS + 1)?,
            body: row.get(META_COLUMNS + 2)?,
          })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
      Ok(paged(found, search.limit))
    })
  }
}
