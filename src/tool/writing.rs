//! The writing entries of the hosted tool (`docs/api.md`, 「The hosted tool」): a note made, part of one changed
//! against the version it was read at, moved into a folder, put in the trash or deleted for good, brought back,
//! shared with people or by a link and taken back, and the people of the person's directory found. Each entry is
//! one call of the service's route, under the same names and with the same fields, made as the person whose own
//! words the turn holds: the note's own sharing says what that person may do to it, so a member holding `read`
//! is refused a write, and nothing here decides it again.
//!
//! The entries that end something or hand a note out carry `ON_THEIR_WORD` in their descriptions, and the host
//! marks the ending ones `destructive`.

use reqwest::Method;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::reading::Listed;
use super::showing::note_line;
use super::{Answer, Calling, Entry, Schemas, note_of, route, schemas_of, written};
use crate::doc::{marked, titled, unfit_blocks};
use crate::model::{fresh_id, note_reference};
use crate::wire::{BlockChange, Link, Member, Note, NoteChanged, NoteMeta, Page, Permission, Person};

/// The step a writer takes on a refusal of the version it read.
const READ_AGAIN: &str =
  "Nothing was written. Read the note again with note_read and make the change against what it holds now.";

/// A route's query, each pair a name and its value.
type Query = Vec<(&'static str, String)>;

/// The note `reference` names: its id, and the owner query every route of one note is called with.
fn named(reference: &str) -> Result<(String, Query), String> {
  let (owner, id) = note_of(reference)?;
  Ok((id.to_owned(), vec![("owner", owner.to_owned())]))
}

/// The answer for one note as it now stands, with a line saying what was done to it.
fn note_answer(done: &str, meta: NoteMeta) -> Result<Answer, String> {
  let lines = vec![done.to_owned(), note_line(&meta)];
  Ok(Answer::reading(lines, written(&Listed::from(meta))?))
}

/// `note_make`: a note of the person's own.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_make input")]
struct MakeAsk {
  /// The note's title, one line of at most 300 characters; the first line of words stands for it where none is
  /// given.
  #[serde(default)]
  title: Option<String>,
  /// Lines of plain words, each a paragraph, in order.
  #[serde(default)]
  lines: Option<Vec<String>>,
  /// Blocks of the note's own TipTap format, after the lines: a heading, a list, a table and the rest.
  #[serde(default)]
  nodes: Option<Vec<Value>>,
  /// The person's folder the note is made in, as `note_folders` names it; the top where none is given.
  #[serde(default)]
  folder: Option<String>,
}

pub struct NoteMake;

crate::tool_entry!(NoteMake);

impl Entry<Calling> for NoteMake {
  const NAME: &'static str = "note_make";

  fn schemas(&self) -> Schemas {
    schemas_of::<MakeAsk, Listed>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: MakeAsk = call.ask()?;
    let paragraphs = ask.lines.unwrap_or_default().into_iter().map(|line| {
      if line.is_empty() {
        json!({ "type": "paragraph" })
      } else {
        json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] })
      }
    });
    let nodes = ask.nodes.unwrap_or_default();
    if let Some(why) = unfit_blocks(&nodes) {
      return Err(format!("Nothing was made: {why}"));
    }
    let content: Vec<Value> = paragraphs.chain(nodes).collect();
    let doc = titled(&json!({ "type": "doc", "content": content }), ask.title.as_deref().unwrap_or(""));
    // Every block written with its id, as the editor writes one, so the note is changed in part from its first
    // version. The process's own number follows the moment and the count, so no id this call gives is one the
    // service gives the note's blocks later, its own being the moment and the count alone.
    let process = std::process::id();
    let doc = marked(&doc, &mut || format!("{}{process:x}", fresh_id()));
    let body = json!({ "doc": doc, "folder": ask.folder });
    let made: NoteMeta = call.service()?.call(Method::POST, "/notes", &[], Some(&body)).await?;
    note_answer("Made the note.", made)
  }
}

/// `note_change`: some blocks or the title of a note changed, against the version it was read at.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_change input")]
struct ChangeAsk {
  /// The note's reference, `<owner>:<id>`, as a list, a search or a read answers it as `ref`.
  note: String,
  /// The version `note_read` answered; a note standing at any other version is refused and nothing is written.
  #[schemars(range(min = 1))]
  version: i64,
  /// The title written into the note's title line.
  #[serde(default)]
  title: Option<String>,
  /// At most 200 changes, applied in order, each naming blocks by the ids `note_read` answered: `replace` a block
  /// whole, `insert` blocks before or after one or at the end, `remove` one with everything inside it.
  #[serde(default)]
  changes: Vec<BlockChange>,
}

/// What `note_change` answers: the note as it now stands, and for each change the ids of the blocks it wrote.
#[derive(Serialize, JsonSchema)]
struct ChangeOut {
  #[serde(flatten)]
  changed: NoteChanged,
  /// `<owner>:<id>`.
  #[serde(rename = "ref")]
  reference: String,
}

pub struct NoteChange;

crate::tool_entry!(NoteChange);

impl Entry<Calling> for NoteChange {
  const NAME: &'static str = "note_change";

  fn schemas(&self) -> Schemas {
    schemas_of::<ChangeAsk, ChangeOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: ChangeAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let body = json!({ "version": ask.version, "title": ask.title, "changes": ask.changes });
    let changed: NoteChanged = call
      .service()?
      .call(Method::POST, &route(&["notes", &id, "changes"]), &query, Some(&body))
      .await
      .map_err(|why| if why.contains(" 409 ") { format!("{why} {READ_AGAIN}") } else { why })?;
    let mut lines = vec![
      format!("Changed the note: it now stands at version {}.", changed.note.version),
      note_line(&changed.note),
    ];
    for (at, ids) in changed.blocks.iter().enumerate() {
      let ids = if ids.is_empty() { "none, a removal".to_owned() } else { ids.join(", ") };
      lines.push(format!("Change {}: blocks written {ids}", at + 1));
    }
    let out = ChangeOut {
      reference: note_reference(&changed.note.owner, &changed.note.id),
      changed,
    };
    Ok(Answer::reading(lines, written(&out)?))
  }
}

/// `note_move`: the person's own note moved into a folder, or out of every folder.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_move input")]
struct MoveAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note, live or in the trash.
  note: String,
  /// The folder's id, as `note_folders` names it; left out, the note stands in no folder.
  #[serde(default)]
  folder: Option<String>,
}

pub struct NoteMove;

crate::tool_entry!(NoteMove);

impl Entry<Calling> for NoteMove {
  const NAME: &'static str = "note_move";

  fn schemas(&self) -> Schemas {
    schemas_of::<MoveAsk, Listed>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: MoveAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let body = json!({ "folder": ask.folder });
    let moved: NoteMeta = call
      .service()?
      .call(Method::PUT, &route(&["notes", &id, "folder"]), &query, Some(&body))
      .await?;
    note_answer("Moved the note.", moved)
  }
}

/// `note_delete`: the person's own note put in the trash, or deleted for good from it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_delete input")]
struct DeleteAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
  /// Deletes a note already in the trash for good, with its images and comments, keeping nothing to bring back.
  #[serde(default)]
  purge: Option<bool>,
}

/// What an entry that ends something answers: which note, and what became of it.
#[derive(Serialize, JsonSchema)]
struct Ended {
  /// `<owner>:<id>`.
  #[serde(rename = "ref")]
  reference: String,
  /// What was done: `trashed`, `purged`, `unshared` or `unlinked`.
  done: String,
}

impl Ended {
  fn answer(reference: &str, done: &str, line: String) -> Result<Answer, String> {
    let out = Ended {
      reference: reference.to_owned(),
      done: done.to_owned(),
    };
    Ok(Answer::reading([line], written(&out)?))
  }
}

pub struct NoteDelete;

crate::tool_entry!(NoteDelete);

impl Entry<Calling> for NoteDelete {
  const NAME: &'static str = "note_delete";

  fn schemas(&self) -> Schemas {
    schemas_of::<DeleteAsk, Ended>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: DeleteAsk = call.ask()?;
    let (id, mut query) = named(&ask.note)?;
    let purge = ask.purge.unwrap_or(false);
    if purge {
      query.push(("purge", "true".to_owned()));
    }
    let _: Value = call.service()?.call(Method::DELETE, &route(&["notes", &id]), &query, None).await?;
    if purge {
      Ended::answer(&ask.note, "purged", format!("Deleted {} for good: nothing of it is kept.", ask.note))
    } else {
      Ended::answer(
        &ask.note,
        "trashed",
        format!("Put {} in the trash: note_restore brings it back.", ask.note),
      )
    }
  }
}

/// `note_restore`: the person's own note brought back from the trash.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_restore input")]
struct RestoreAsk {
  /// The note's reference, `<owner>:<id>`, as `note_list` with `view` `trash` answers it.
  note: String,
}

pub struct NoteRestore;

crate::tool_entry!(NoteRestore);

impl Entry<Calling> for NoteRestore {
  const NAME: &'static str = "note_restore";

  fn schemas(&self) -> Schemas {
    schemas_of::<RestoreAsk, Listed>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: RestoreAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let service = call.service()?;
    let path = route(&["notes", &id]);
    let mut trashed = query.clone();
    trashed.push(("deleted", "true".to_owned()));
    let held: Note = service.get(&path, &trashed).await?;
    let body = json!({ "version": held.meta.version, "restore": true });
    let restored: NoteMeta = service.call(Method::PATCH, &path, &query, Some(&body)).await?;
    note_answer("Brought the note back from the trash.", restored)
  }
}

/// `note_members`: who the person's own note is shared with.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_members input")]
struct MembersAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
}

/// The members of a note as they now stand.
#[derive(Serialize, Deserialize, JsonSchema)]
struct MembersOut {
  items: Vec<Member>,
}

fn members_answer(done: Option<&str>, reference: &str, members: Vec<Member>) -> Result<Answer, String> {
  let mut lines: Vec<String> = done.map(str::to_owned).into_iter().collect();
  if members.is_empty() {
    lines.push(format!("{reference} is shared with nobody."));
  }
  lines.extend(
    members
      .iter()
      .map(|member| format!("{}  {}  since {}", member.user, member.permission.word(), member.shared_at)),
  );
  Ok(Answer::reading(lines, written(&MembersOut { items: members })?))
}

pub struct NoteMembers;

crate::tool_entry!(NoteMembers);

impl Entry<Calling> for NoteMembers {
  const NAME: &'static str = "note_members";

  fn schemas(&self) -> Schemas {
    schemas_of::<MembersAsk, MembersOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: MembersAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let page: Page<Member> = call.service()?.get(&route(&["notes", &id, "members"]), &query).await?;
    members_answer(None, &ask.note, page.items)
  }
}

/// `note_share`: the person's own note shared with people.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_share input")]
struct ShareAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
  /// 1 to 100 account keys, each a `user` `note_people` answers; one already shared with is given `permission`.
  #[schemars(length(min = 1, max = 100))]
  users: Vec<String>,
  /// `read` or `edit`.
  permission: Permission,
}

pub struct NoteShare;

crate::tool_entry!(NoteShare);

impl Entry<Calling> for NoteShare {
  const NAME: &'static str = "note_share";

  fn schemas(&self) -> Schemas {
    schemas_of::<ShareAsk, MembersOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: ShareAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let body = json!({ "users": ask.users, "permission": ask.permission });
    let page: Page<Member> = call
      .service()?
      .call(Method::POST, &route(&["notes", &id, "members"]), &query, Some(&body))
      .await?;
    members_answer(Some(&format!("Shared {}; its members now:", ask.note)), &ask.note, page.items)
  }
}

/// `note_unshare`: one person taken off the person's own note.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_unshare input")]
struct UnshareAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
  /// The member's account key, as `note_members` answers it.
  user: String,
}

pub struct NoteUnshare;

crate::tool_entry!(NoteUnshare);

impl Entry<Calling> for NoteUnshare {
  const NAME: &'static str = "note_unshare";

  fn schemas(&self) -> Schemas {
    schemas_of::<UnshareAsk, Ended>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: UnshareAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let _: Value = call
      .service()?
      .call(Method::DELETE, &route(&["notes", &id, "members", &ask.user]), &query, None)
      .await?;
    Ended::answer(&ask.note, "unshared", format!("{} no longer reaches {}.", ask.user, ask.note))
  }
}

/// `note_link`: the person's own note handed out under a link anyone holding it opens.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_link input")]
struct LinkAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
  /// Epoch milliseconds in the future the link stops opening at; a link that never ends where none is given.
  #[serde(default)]
  expires_at: Option<i64>,
}

/// What `note_link` answers: the link, and the path its page opens at under the console's own address.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct LinkOut {
  #[serde(flatten)]
  link: Link,
  /// `/note/share/<token>`, under the console's own address.
  page: String,
}

pub struct NoteLink;

crate::tool_entry!(NoteLink);

impl Entry<Calling> for NoteLink {
  const NAME: &'static str = "note_link";

  fn schemas(&self) -> Schemas {
    schemas_of::<LinkAsk, LinkOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: LinkAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let body = json!({ "expiresAt": ask.expires_at });
    let link: Link = call
      .service()?
      .call(Method::POST, &route(&["notes", &id, "link"]), &query, Some(&body))
      .await?;
    let page = route(&["note", "share", &link.token]);
    let ends = link
      .expires_at
      .map_or("It never ends.".to_owned(), |at| format!("It stops opening at {at}."));
    let lines = vec![format!(
      "{} opens to anyone holding the console's address with {page}. {ends}",
      ask.note
    )];
    Ok(Answer::reading(lines, written(&LinkOut { link, page })?))
  }
}

/// `note_unlink`: the live link of the person's own note ended.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_unlink input")]
struct UnlinkAsk {
  /// The note's reference, `<owner>:<id>`; the person's own note.
  note: String,
}

pub struct NoteUnlink;

crate::tool_entry!(NoteUnlink);

impl Entry<Calling> for NoteUnlink {
  const NAME: &'static str = "note_unlink";

  fn schemas(&self) -> Schemas {
    schemas_of::<UnlinkAsk, Ended>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: UnlinkAsk = call.ask()?;
    let (id, query) = named(&ask.note)?;
    let _: Value = call
      .service()?
      .call(Method::DELETE, &route(&["notes", &id, "link"]), &query, None)
      .await?;
    Ended::answer(&ask.note, "unlinked", format!("{} has no link that opens it now.", ask.note))
  }
}

/// `note_people`: the people of the person's own directory, whose account keys a share names.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(title = "note_people input")]
struct PeopleAsk {
  /// 1 to 200 characters held in a person's name, unit, title or duty.
  #[schemars(length(min = 1, max = 200))]
  q: String,
  /// 1 to 50; 20 where none is given.
  #[serde(default)]
  #[schemars(range(min = 1, max = 50))]
  limit: Option<i64>,
}

/// What `note_people` answers.
#[derive(Serialize, JsonSchema)]
struct PeopleOut {
  items: Vec<Person>,
}

pub struct NotePeople;

crate::tool_entry!(NotePeople);

impl Entry<Calling> for NotePeople {
  const NAME: &'static str = "note_people";

  fn schemas(&self) -> Schemas {
    schemas_of::<PeopleAsk, PeopleOut>()
  }

  async fn answer(&self, call: Calling) -> Result<Answer, String> {
    let ask: PeopleAsk = call.ask()?;
    let mut query = vec![("q", ask.q)];
    if let Some(limit) = ask.limit {
      query.push(("limit", limit.to_string()));
    }
    let page: Page<Person> = call.service()?.get("/people", &query).await?;
    let lines = page
      .items
      .iter()
      .map(|person| {
        let beside = [person.unit.as_str(), person.title.as_str()]
          .into_iter()
          .filter(|part| !part.is_empty())
          .collect::<Vec<_>>()
          .join(", ");
        format!("{}  {}  {beside}", person.user, person.name)
      })
      .collect::<Vec<_>>();
    Ok(Answer::reading(lines, written(&PeopleOut { items: page.items })?))
  }
}
