# The boundary API

Every route bmo-note answers, the events it publishes, and the calls it makes. The wire format is the
platform's (bmo-chat `docs/conventions.md`): camelCase keys, times in epoch milliseconds, ids as
strings, a failure a non-2xx status with `code` (kebab-case) and `error` (an English sentence), a list
`{items, more}` read with `after` and `limit`; on the note list and the event page `limit` is 1 to 200, 50 where none is
given. A note document travels as a JSON object in the `doc` field: the ProseMirror JSON of one TipTap document, a `doc` node holding a `title` node and the note's
blocks (`docs/design.md`, 「What a note is」).

## The control port

The service listens on the loopback at the address `env/note.toml` names (`[server] listen`, by
convention `127.0.0.1:13129`), under `Authorization: Bearer <…>`: one of two tokens, or a unit's own key
(「Who calls」).

- The service token (`[server] token`), on every route but the console face's own (「Console」). A
  service-token call acts for one account in one of two ways:
  - naming a reader in `Owner-Key`, it acts for that reader exactly as a console call does: the reader's own
    notes, and on the routes of one note another account's note named with `owner`, reached as a member as
    far as the share opens it (「Sharing」); this is the road of a caller acting for a person, such as an
    agent's tool;
  - carrying no `Owner-Key` header at all, it acts for the account its `owner` query names, with an owner's
    every right. A header that is there but empty or does not read as text names no reader and is refused
    403 `forbidden`, never taken as this second way.
- The console credential (`[console] token`), with the reader's headers the console sets on every call
  it relays. The console face's guard holds such a call to the manifest's role and owner key
  (「Console」); the route then reads the account from the `Owner-Key`, and one longer than 200
  characters is refused as one missing. On the routes of one note, such a call may name another
  account with the `owner` query: it then reaches that account's note as a member, as far as the
  share opens it (「Sharing」). An `owner` naming the reader is the reader's own note.

A call with no credential is 401 `unauthorized`, and so is a wrong one where no account service is named; a
console call the role or the owner key refuses is 403 `forbidden`.

## Who calls

A bearer that is neither token is a unit's key, and the account service answers for it (`POST /callers/check`)
with what the note's design (`relations.toml`, declared at each start under the note's own key) gives the unit:

| routes | the key's unit holds | the person |
|---|---|---|
| `/links/*` | `viewer` on `note/link-read:root`, asked of the key alone | named by `Owner-Key` |
| `/project-source/*` | `viewer` on `note/source:*` | named by `Owner-Key` |
| the share reads | `viewer` on `note/link:*` | none |
| the removal routes | on `note/removal:*`, `viewer` to read and `editor` to remove | named by `Owner-Key` where the caller names one |
| `GET /events` naming nobody | `viewer` on `note/stream:events` | none |
| `GET /health` | `viewer` on `note/health:root` | none |
| the console face | `editor` on `note/console:root` | the face's own reading of the call |
| every other route | on `note/screen:*`, `viewer` to read and `editor` to change | named by `Owner-Key` |

- **A key naming a person is asked twice,** and both must hold: the unit's own line on the object, and the
  person's right, which the account service judges with whether the unit acts for them (`act_for`). A key that is
  no account id is refused 403.
- **A key naming no person is never the platform:** it passes only where its unit holds the object itself, and a
  route of a person refuses it. It acts as no `owner` query.
- **`Owner-Role` is read only from the console's key,** the one holding `editor` on `note/console:root`.
- **A refusal** is 403 `forbidden`, for a key unknown to the account service or without the relation; 503
  `access-unchecked` where the account service gives no answer.

## Health

| Method | Path | Does |
|---|---|---|
| GET | `/health` | `ready`, `reason` (null when ready), `version` |

The service is ready once its store is open and every stored document is of the editor's format; while
any note still holds a document the earlier editor wrote, it answers `ready` false with a `reason`
naming how many, until the migration has converted them (`docs/design.md`, 「What a note is」). Agency, which the
Agent asks (「Agent」), is no part of its readiness: an ask answers for itself. A call that reads a stored document that
does not read answers 500 `failed`, the `error` naming the note.

## Notes

| Method | Path | Does |
|---|---|---|
| GET | `/notes?deleted=&shared=&folder=&sort=&after=&limit=` | The caller's notes in the order `sort` names, newest changed first where it names none — `{items, more}`; `deleted=true` answers the trash, `shared=true` the live notes other accounts share with the caller, and `folder` the caller's live notes standing in the folder it names, or, empty, in none |
| POST | `/notes` | Makes a note: `id?`, `doc`, `folder?` — 201, or 200 with the note as it stands where the id is already held (idempotent by id; the stored document unchanged) |
| GET | `/notes/{noteId}?owner=&opened=&deleted=` | One note with its document; `opened=true` records that the caller opened it (「What was opened」); `deleted=true` answers the caller's own note where it rests in the trash |
| PATCH | `/notes/{noteId}?owner=` | Saves: `version` (required), `doc?`, `restore?` — 200, or 409 `version-conflict` answering the current metadata |
| POST | `/notes/{noteId}/changes?owner=` | Changes some of its blocks or its title on the stored document: `version` (required), `title?`, `changes` — 200 `{note, blocks}`, or 409 `version-conflict` answering the current metadata (「Changing part of a note」) |
| DELETE | `/notes/{noteId}?purge=` | Moves the note to the trash, or, with `purge=true`, deletes it for good where it stands trashed, with everything kept beside it (`docs/design.md`, 「Storage」) — 204 |
| PUT | `/notes/{noteId}/icon?owner=` | Sets the note's icon: `icon` (empty clears it) — 200 the metadata. The version and `changedAt` stay as they stand |
| PUT | `/notes/{noteId}/folder` | Moves the caller's own note, live or trashed, into a folder: `folder` (a folder id, or null for none) — 200 the metadata. The version and `changedAt` stay as they stand |
| POST | `/notes/{noteId}/duplicate?owner=` | Makes a note of the caller's own from one the caller reads: `id?`, `title` — 201 the copy's metadata |
| PUT | `/notes/{noteId}/blobs/{blobId}?owner=` | Stores one image with the live note: the body is its bytes, `content-type` its image type — 204; an id already held keeps the bytes it was first given (a re-upload answers the same 204 whatever it carries) |
| GET | `/notes/{noteId}/blobs/{blobId}?owner=` | One stored image: its bytes with the type it was stored under, `cache-control: private, max-age=31536000, immutable`; 404 where none stands |
| GET | `/notes/{noteId}/backlinks?owner=` | The live notes the caller reads whose documents link to this note, newest changed first — `{items, more}`, `more` always false |

A note metadata is `id`, `owner` (the account key the note belongs to), `title` (may be empty; the
screen names an empty one by its own word), `version` (a whole number from 1, held up on each save),
`createdAt`, `changedAt`, `size` (stored doc bytes), `deletedAt` (null while the note lives),
`access`, what the caller holds of it: `owner`, or the member's `edit` or `read`, `icon`, the note's
icon (a short string, empty where it has none), and `folder`, the id of the owner's folder it stands in,
null where it stands in none and always null to a member (「Folders」). A note read adds `doc`. A write's
`id` is 1 to 64 letters, digits, `-` and `_`, never one of the words `search` and `recent`, which name
routes under `/notes`; one is made where none is given (lowercase hexadecimal).

A `doc` is one JSON object whose `type` is `doc` and whose `content` is an array of nodes, each an object
with a string `type`; anything else is 422 `bad-doc`. The service stores it as it came and reads from it,
never from the caller, the note's title (the `title` node's words, else the first line of words the
blocks hold, at most 300 characters), its plain text for search (every block's words, one line a block,
a table's cells and a note link's title among them) and its links (each `mention` node's `id` and
`owner`, the note it links). A `doc` past `[notes] max_doc_bytes` as stored is 413 `too-large`; a
`version` below 1 or a body that is not one object is 400 `bad-request`; a note the account does not hold live is 404 `not-found`; a `restore` or `doc` write
on a trashed note is 422 `trashed`; a `purge` of a live note is 422 `not-trashed`. A `PATCH` whose
`version` is below the stored one answers 409 `version-conflict`; one at or above it saves (a writer
who read ahead of the service loses nothing it did not already hold). `restore=true` with no `doc`
moves a trashed note back to life and writes nothing else; on a live note it changes nothing.
`deleted=true` with `shared=true`, and `folder` beside either, is 400 `bad-request`. A `folder` on a
creation, a list or a move that names no folder of the caller's is 422 `no-folder`.

A list's `sort` is `changed` (newest changed first, the default), `created` (newest made first) or
`title` (by title, letters compared without regard to case, untitled notes last, then by id). Its
cursor is the last row's key in that order: `changedAt:id`, `createdAt:id`, or `<title>:id` with the
title written as unpadded base64url of its UTF-8, so a title's own colons never part the cursor; the
shared view's adds `:owner`, since two accounts may each hold a note at one id. A cursor that does not
read for the sort named is 400 `bad-request`.

A read with `deleted=true` answers the caller's own note where it rests in the trash and nothing else: a
live note, another account's note and one naming a member's `owner` are 404 `not-found`. A read with
`opened=true` answers as a read does and records the moment (「What was opened」); a trashed note's read
records nothing.

An `icon` is at most 16 characters with no control character, its ends trimmed; it needs the note live
and the caller's writes, and publishes `note.saved`. A duplicate is a new note of the caller's own: the
source's document copied with the call's `title` written into its title node and its comment marks
taken off, its images, icon, text and links copied (the screen marks the title as a copy in the reader's
language), and no threads; the source is any note the caller reads live, their own or one
shared with them at either permission, and anything else is 404 `not-found` as a read is. Its `id` is
chosen as a creation's is, and one the caller already holds is 400 `bad-request`; it publishes
`note.saved` to the caller, as a creation does. A copy of the caller's own note stands in the source's
folder; a copy of a note shared with the caller stands in none.

A move into a folder is the owner's alone (403 `forbidden` to a member), reaches the note live or in the
trash, and publishes `note.filed` to the owner; it writes nothing else of the note.

The blob routes stand under the note: a `PUT` needs the note live (a trashed note is 422 `trashed`, no
note 404), its `content-type` must name an image, its `blobId` must be 1 to 128 letters, digits, `-`,
`_` and `=` (the editor's ids, and the digests the earlier editor named its images by), and its bytes must not pass `[notes] max_blob_bytes` (413
`too-large`). A
`GET` answers wherever the note stands, live or trashed, to its owner, and to a member while the note
lives (「Sharing」); a purge has taken the blobs.

A backlink row is the linking note's metadata, as the caller holds it; a note linking from the trash, one
the caller does not read, and the note itself are never answered. The route needs the note live and read
by the caller.

A service-token call on these routes answers for the reader its `Owner-Key` names, else for the `owner` it
names; one naming neither is 422 `no-owner` (「The control port」).

### Changing part of a note

A writer that holds no editor, such as an agent's tool, changes a note without sending its whole document:
it names the blocks it changes by their block ids (`docs/design.md`, 「What a note is」), and the service lays
the change on the document it stores.

- **The body.** `version` is the version the writer read, a whole number from 1; `title`, where given, is
  written into the title node (one line of at most 300 characters, its ends trimmed); `changes` is a list of
  at most 200 block changes, applied in order, each an object whose `op` names it:
  - `replace`: `block`, the id of the block replaced, and `node`, the block that takes its place whole;
  - `insert`: `nodes`, a list of blocks put in as siblings, right `before` or right `after` the block either
    names, or at the end of the note where neither is given; an insert naming both is 422 `bad-doc`;
  - `remove`: `block`, the id of the block taken out with everything inside it.
  A call naming neither a title nor a change, more than 200 changes, an `op` of another name or a field an
  `op` does not take is 400 `bad-request`.
- **What a node is.** A block of the document's own format: an object with a string `type` that is neither
  `doc`, `title` nor a node of a line (`text`, `mention`, `hardBreak`), holding at any depth only the kinds the
  note holds (its blocks, a table's rows and cells, and the nodes of a line) and only the marks the note's editor
  holds (`link`, `bold`, `italic`, `strike`, `underline`, `code`, `comment`), since the editor opens a document
  holding any other kind or mark as an empty one, and put where its kind stands: a
  list item inside a list of its kind and nothing else there, a row inside a table and a cell inside a row and
  nothing else there, and every other block anywhere else. Anything else is 422 `bad-doc`, naming the kind.
  A block id named anywhere in the tree is found there, a block inside a list or a table among them, and one
  the document does not hold where the change names it is 422 `no-block`.
- **The ids.** A node given keeps no block id of its own: a replacing node takes the id of the block it
  replaces, and every other block it brings, nested ones included, takes a fresh id from the service; a block
  of the stored document still holding none, or repeating one met earlier in the document, is given one too,
  as the editor gives it.
- **From the version read, and from no other.** A `version` that is not the stored one, below it or above it,
  is 409 `version-conflict` answering the current metadata, and nothing is written: a change never lands on
  words its writer did not read. The change is written as a save is, the version held up by one, the title,
  text and links derived again, and the stored document capped as a save's (413 `too-large`).
- **Whole or not at all.** A call whose changes do not all apply writes nothing.
- **Who changes.** As a save: the owner, or a member holding `edit` (403 `forbidden` for `read`); a note in
  the trash is 422 `trashed`.
- **The answer** is `note`, the note's metadata as it now stands, and `blocks`, for each change in order the
  ids of the blocks it wrote: the replaced block's id, the inserted blocks' fresh ids, and none for a removal.
- It publishes `note.saved` with the version it made.

### Comments

| Method | Path | Does |
|---|---|---|
| GET | `/notes/{noteId}/threads?owner=` | The note's threads, oldest first, each with its comments — `{items, more}`, `more` always false |
| POST | `/notes/{noteId}/threads?owner=` | Starts a thread: `id`, `quote`, `body` — 201 the thread; 200 the thread as it stands where the id is already held |
| PATCH | `/notes/{noteId}/threads/{threadId}?owner=` | Resolves or reopens: `resolved` — 200 the thread |
| DELETE | `/notes/{noteId}/threads/{threadId}?owner=` | Deletes the thread whole — 204, whether it stood or not |
| POST | `/notes/{noteId}/threads/{threadId}/comments?owner=` | Replies: `body` — 201 the comment |
| DELETE | `/notes/{noteId}/threads/{threadId}/comments/{commentId}?owner=` | Deletes one comment, and the thread with its last — 204, whether it stood or not |

- **A thread** is `id`, `quote` (the words it was laid on, as they read then), `author` (the account key
  that started it), `createdAt`, `resolvedAt` and `resolvedBy` (null while it is open), `anchored`
  (whether the note's stored document holds a comment mark of the thread's id), `comments`, oldest
  first, and `mine`, whether the caller started it. **A comment** is `id`, `author`, `body`, `createdAt` and
  `mine`, whether the caller wrote it. A thread id is chosen by the caller, 1
  to 64 letters, digits, `-` and `_`, and is the `thread` attribute of the `comment` marks laid for it;
  a comment id is made by the service. A `quote` is at most 1,000 characters and a `body` 1 to 10,000,
  its ends trimmed; outside those, 400 `bad-request`.
- **Who reaches them.** The reads answer the owner and every member while the note lives, and the
  owner's own trashed note. Starting, replying, resolving and reopening need the note live and the
  caller's writes — the owner, or a member holding `edit` (403 `forbidden` for `read`; 422 `trashed` for
  a note in the trash). A comment is deleted by its author or the owner, and a thread whole by its
  author or the owner; anyone else is 403 `forbidden`. A thread or comment that does not stand is 404
  `not-found` where a write names it, and a delete of one answers 204 as the deletes of a link and a
  member do.
- Each write publishes `note.commented`.

### Agent

| Method | Path | Does |
|---|---|---|
| POST | `/notes/{noteId}/agent?owner=` | One ask of the note assistant: `mode`, `lines`, `instruction`, `turns`, `talk` — 200 `{answer}`, the agent's words, or null where it said nothing |

- **The ask.** `mode` is `passage`, one passage of the note, or `note`, the whole note (`docs/design.md`,
  「Agent」, 「The talk panel」); `lines` is that text in the note's line grammar, one string a line;
  `instruction` is what the reader asks now, 1 to 10,000 characters with its ends trimmed; `turns` is the
  rounds said before it over the same text, oldest first, each `owner` (true for the reader's) and `text`;
  `talk`, with `note` alone, names the talk the ask is a round of, 1 to 100 characters the panel makes as the talk
  begins. Anything else is 400 `bad-request`.
- **Who asks.** It needs the note live and the caller's writes, as a save does: a member holding `read` is 403
  `forbidden`, and a note the caller does not reach live is 404 `not-found`. Agency is asked nothing then.
- **What it asks.** One slot of the role `[agent] role` names, `note-assistant`, under an owner of its own,
  asked under a supervisor agency has registered under the reader's account, the first by name of those
  `GET /supervisors?ownerAccount=` answers, so it is let in on an agent of the reader's account alone; a
  platform administrator's — a console call whose `Owner-Role` is `administrator` — under the supervisor `[agent]
  supervisor` names, or as any reader's where it names none. Which account answers is agency's to say and never
  this service's, which judges no supervisor by the letters of its name: where a supervisor is named it reads that
  supervisor's own registration from agency (`GET /supervisors/{supervisorName}`) and takes the account that row is
  filed under, or runs on its organisation unit where no account files it. A supervisor filed under neither, and a
  name agency holds no row for, answer nothing: the ask is refused before a slot is asked, since agency itself
  admits such a slot and only refuses the turn that runs on it. A slot agency answers under another account than
  the one asked for is given back unused and the ask is 502 `unanswered`. An account that holds no agent of the
  role is first given one, named `<role>-u<key>`, on the road and the settings of the role's agent of no account.
  On the slot, once it is let in, one session on
  agency's `plain` line with the service's own instructions for the mode as its `systemPrompt` and no tool
  allowed, and one send. The send's whole prompt is one JSON object: `noteId`, `title`
  (the stored note's), `lines`, `instruction` and `rounds`, each `by` (`person` or `assistant`) and `text`.
  Whatever the ask ends in, everything it held is given back by its owner. The service waits for the slot and the
  send however long they take; a caller that lets go ends the ask, and what it held is given back all the same.
  An answer that opens a code fence and never closes it is 502 `unanswered`, its sentence naming the note; an
  answer with no fence at all is returned as `{answer}` words.
- **A talk's next round.** Where the service keeps a session for the talk an ask names, under the same reader and
  note (`docs/design.md`, 「The talk panel」), the session's start names it as `continues`, with the whole prompt
  as `continuesElse`, and the send's prompt is one JSON object of the round alone: `instruction`, `lines` only
  where they differ from what that session last read, and `title` only where it differs. Every other ask starts
  afresh with the whole prompt. A send that answered keeps its `reply.sessionId` for the talk's next round, with
  the lines and the title the session last read; one that names none drops the talk's session. A talk's session
  is dropped once it stands idle for an hour, and the longest idle goes first past the 256 talks the service
  keeps; the service keeps them in its memory alone.
- **Refusals.** 503 `no-agent` where no agency is named, its token cannot be read, agency has registered no
  supervisor under the account an ask stands under, or the supervisor the settings name for an administrator's ask
  is filed under neither an account nor an organisation unit; 502 `unanswered`
  where agency refused a step, could not be reached, answered a body that does not read or a slot with no state or a
  role with no list of agents, or the turn ended with no answer, the `error` naming why.

### Folders

| Method | Path | Does |
|---|---|---|
| GET | `/folders` | The caller's folders, by name, letters compared without regard to case, then by id — `{items, more}`, `more` always false |
| POST | `/folders` | Makes a folder: `id?`, `name`, `parent?` — 201 the folder, or 200 the folder as it stands where the id is already held |
| PATCH | `/folders/{folderId}` | Renames or moves it: `name?`, `parent?` (a folder id, or null for the top; left out, it stays) — 200 the folder |
| DELETE | `/folders/{folderId}` | Deletes the folder: its notes and folders move up into its parent, or to the top, and its bookmarks go — 204, whether it stood or not |

- **A folder** is `id`, `parent` (the folder it stands in, null at the top), `name` and `createdAt`. It is
  the caller's own (`docs/design.md`, 「Folders」): every route here answers the caller's account alone, and
  no member reaches another's. An `id` is chosen as a note's is, 1 to 64 letters, digits, `-` and `_`; one is
  made where none is given. A `name` is 1 to 100 characters, one line, its ends trimmed; outside those, 400
  `bad-request`.
- **Where it stands.** A `parent` that names no folder of the caller's is 422 `no-folder`; one that is the
  folder itself or a folder it holds is 422 `folder-cycle`; one that would stand the folder, or the deepest
  folder it holds, past the eighth level is 422 `too-deep`. A rename or a move of a folder that does not
  stand is 404 `not-found`.
- Each write publishes `folder.changed` to the caller, with the folder's id.

### Bookmarks

| Method | Path | Does |
|---|---|---|
| GET | `/bookmarks` | The caller's bookmarks, first made first — `{items, more}`, `more` always false |
| POST | `/bookmarks` | Bookmarks a folder, a note or a line: `kind`, and `folderId`, or `noteId` and `noteOwner?`, and for a line `block` and `quote` — 201 the bookmark, or 200 the bookmark as it stands where the caller already holds one of the same |
| DELETE | `/bookmarks/{bookmarkId}` | Takes the bookmark off — 204, whether it stood or not |

- **A bookmark** is `id`, `kind` (`folder`, `note` or `line`), `createdAt`, `folder` (the folder, for a
  folder's), `note` (the note's metadata as the caller holds it, for a note's and a line's), `block` and
  `quote` (for a line's: the block id it is anchored to, and the words the block holds in the note's stored
  document, one line of at most 300 characters, or the words it held when it was made where no block of
  that id stands) and `anchored` (for a line's, whether a block of its id stands in the note's stored
  document; true for the others). What a kind does not name is null.
- **What it names.** A folder's names one of the caller's own folders (404 `not-found` otherwise). A note's
  and a line's name a note the caller reads live: their own, with `noteOwner` left out or naming
  themselves, or another account's shared with them, `noteOwner` naming that account (404 `not-found`
  otherwise, 422 `trashed` for the caller's own note in the trash). A line's `block` is 1 to 64 letters,
  digits, `-` and `_`, and its `quote` at most 300 characters; anything else is 400 `bad-request`. The
  block is not looked for when the bookmark is made: `anchored` says whether it stands.
- **Whose it is.** A bookmark is the caller's own, kept by their account, and neither the owner of a note
  nor its members see one another's. The list answers only what the caller reads live at the moment of the
  read: a bookmark of a note trashed, of a share taken back, or of a note purged drops out of it, and comes
  back with a restore or a new share while it stands. A purge takes every bookmark of the note and of its
  lines; a folder's deletion takes its bookmarks.
- Each write publishes `bookmark.changed` to the caller.

### What was opened

| Method | Path | Does |
|---|---|---|
| GET | `/notes/recent?limit=` | The notes the caller opened most recently, newest first — `{items, more}`, each row the note's metadata and `openedAt` |

A read with `opened=true` records, for the caller's account, the moment it opened the note; the store
keeps each account's latest 100 and lets older ones go. `limit` is 1 to 50, 20 where none is given. As
the bookmarks, the list answers only what the caller reads live at the moment of the read.

### People

| Method | Path | Does |
|---|---|---|
| GET | `/people?q=&limit=` | The people of the reader's directory whose name, unit, title or duty holds `q` — `{items, more}`, `more` always false |

- **Whose directory.** The account service's people directory (bmo-web's `docs/accounts.md`, 「The people
  directory」), searched for the caller's account: the people of the reader's own company. The account service
  judges the reader by its own key, so the route answers nobody the reader's directory does not hold.
- **The search.** `q` is 1 to 200 characters, its ends trimmed; `limit` is 1 to 50, 20 where none is given;
  anything else is 400 `bad-request`.
- **A person** is `user`, the account key a share names (「Sharing」), `name`, `unit`, the name of their
  organisation unit, and `title`, their title as one line, the last two empty where the directory answers
  none. A person the directory answers no key for is left out.
- **Refusals.** 503 `no-directory` where the settings name no account service (「Settings」); 502
  `directory-failed` where it could not be reached, refused the search or answered what does not read.

### Search

| Method | Path | Does |
|---|---|---|
| GET | `/notes/search?q=&in=&titleOnly=&since=&sort=&after=&limit=` | The notes the caller reads whose title or text holds what `q` asks — `{items, more}` |

- **What it finds.** `q` is 1 to 200 characters. It is read as terms parted by spaces, a run between two
  double quotes standing as one term, its spaces and all; every term must stand in the note, each as a
  run of characters inside a word or across words, letters compared without regard to case. A term
  that is a quoted phrase therefore matches exactly that run. The title and the plain text the client
  supplied (「Notes」) are searched; a note with no text supplied is found by its title alone. A `q`
  with no term is 400 `bad-request`.
- **The index and its least length.** The store indexes the title and the text with SQLite's full-text
  search under its trigram tokenizer, which finds a run of three characters or more anywhere in a word,
  Korean included. A term shorter than three characters cannot be read from that index: where every
  term is that short, the route finds the notes whose title holds each term as a plain substring, and
  reads no text; where a short term stands beside a longer one, the longer ones are read from the index
  and the short one must stand as a substring of the title or the text.
- **Where it looks.** `in` names the views searched, comma-separated: `mine`, the caller's own live
  notes; `shared`, the live notes shared with the caller; `trash`, the caller's own notes in the trash.
  `mine,shared` where none is given; any other word is 400 `bad-request`. Nothing else is ever answered:
  another account's note only while it lives and is shared with the caller, at the permission it is
  shared at, and a note in the trash to its owner alone.
- **Filters.** `titleOnly=true` searches the titles alone. `since` (epoch ms) keeps the notes changed at
  or after it.
- **Order.** `sort` is `best` (the default), `changed` (newest changed first) or `created` (newest made
  first). The best match ranks the index's relevance with a title match weighing ten times a text match,
  and a note changed in the last seven days ahead of one as relevant changed before; a search of short
  terms alone has no relevance and stands newest changed first.
- **Pages.** `limit` is 1 to 50, 20 where none is given; `after` is how many rows of the same search were
  already read, 0 where none is given.
- **A row** is the note's metadata — `owner` says whose note it is — with `titleHits`, the places in the
  title where a term stands, and `snippet`: a stretch of the text around the first place a term stands,
  `text`, with `hits`, the places a term stands in it; null where no term stands in the text, or where
  the search read titles alone. A place is `[start, end)` in UTF-16 code units, the way a browser's
  string counts, and the stretch is cut at most 40 characters before its first hit and runs to at most
  160 characters, its line breaks laid flat.

## Sharing

The owner shares a note by one link and with members (`docs/design.md`, 「Who owns a note, and who it
is shared with」), on the routes below, each answered to the note's owner alone: a member is refused as
「What a member reaches」 says, and a call reaching a note that is neither the caller's nor shared with
them is 404 `not-found`. A write on a note in the trash
(making a link, sharing, changing a permission) is 422 `trashed`; a read or a removal answers wherever
the note stands.

| Method | Path | Does |
|---|---|---|
| GET | `/notes/{noteId}/link` | The note's live link — 404 `not-found` where none stands |
| POST | `/notes/{noteId}/link` | Makes the link: `expiresAt?` (epoch ms, in the future; none for a link that never ends) — 201 the link made, or 200 the live link that already stands |
| DELETE | `/notes/{noteId}/link` | Ends the live link — 204, whether one stood or not |
| GET | `/notes/{noteId}/members` | Who the note is shared with, oldest share first — `{items, more}`, `more` always false |
| POST | `/notes/{noteId}/members` | Shares with people: `users` (1 to 100 account keys), `permission` (`read` or `edit`) — 200 the members as they now stand; a member already standing is given the permission |
| PATCH | `/notes/{noteId}/members/{user}` | Changes one member's permission: `permission` — 200 the member, 404 where the note is not shared with that key |
| DELETE | `/notes/{noteId}/members/{user}` | Takes one member off — 204, whether they stood or not |

- **A link** is `token`, `noteId`, `createdAt`, `expiresAt` (null where it never ends). Its token is
  random, 32 letters, digits, `-` and `_`. A note has at most one live link; one past its end opens
  nothing and is swept away when the note's link is next read or made. An `expiresAt` that is not in the
  future is 400 `bad-request`.
- **A link's relation:** `link:<SHA-256 of the token>` as `viewer` of `note/link:<the same>`, ending where the
  link ends, written as the link is made (else at its first opening) and removed as the link is ended. A share
  read opens a link only where the link stands and the account service says its relation does too.
- **A member** is `user` (the account key), `permission` and `sharedAt`. A key is 1 to 200 characters;
  the owner's own key is 400 `bad-request`, as is a permission other than `read` and `edit`.

### What a member reaches

A console call naming the owner with `owner` on the routes of one note reaches a live note shared with
the reader:

- with `read`: `GET /notes/{noteId}` (without `deleted`), `GET /notes/{noteId}/blobs/{blobId}`, its
  backlinks, its threads, the reader's own bookmarks of it and of its lines, and a duplicate of it;
- with `edit`: those, and `PATCH /notes/{noteId}` without `restore`,
  `PUT /notes/{noteId}/blobs/{blobId}` and `PUT /notes/{noteId}/icon`, as the owner's own, and the
  comment writes as 「Comments」 opens them;
- with either, nothing else: a write a `read` share does not open, a trash, a purge, a restore, a move into
  a folder and the sharing routes are 403 `forbidden`.

A note not shared with the reader, one in the trash, and one whose share was taken back are 404
`not-found`, as a note that does not stand is.

### Share reads

The note's share page reads with the link's token alone, with no owner key and no role, under the
service token, the console credential (「Console」) or a unit's key (「Who calls」):

| Method | Path | Does |
|---|---|---|
| GET | `/shares/{token}` | The note the link opens: `id`, `title`, `changedAt`, `size`, `expiresAt` and `doc`, the document with its comment marks taken off |
| GET | `/shares/{token}/blobs/{blobId}` | One of that note's images, as the note's own image route answers it |

A token that opens nothing, an ended link's, an unknown one's, one whose note stands in the trash, or one whose
relation was taken away, is 404 `not-found`; where the account service is not named or does not answer for the
relation, 503 `access-unchecked`.

## Linked notes

The note service attaches as bmo-app-sdk's `docs/attach.md` states: it offers the one kind `note`, declared in
`bmo-app.toml`, and answers the three reads under `/links`, each called with the service token or a unit's key
(「Who calls」) and the reader's account in `Owner-Key`, and each answers only the notes that reader reads: their own
live notes and the live notes shared with them. A note's reference is `<owner>:<id>`. The same reads also stand under
`/project-source`, for bmo-project's source contract.

| Method | Path | Does |
|---|---|---|
| GET | `/links/find?kind=&q=&limit=` | The reader's notes whose title or text holds `q`, best first as the search ranks them, or the reader's own newest changed where `q` names nothing — `items`, each `ref` and `title`; at most 50, 20 where no limit is given |
| POST | `/links/resolve` | For `refs` (at most 200), each `ref` with `state`: `ok` with `title`, `icon`, `changedAt` and `path`, the console path that opens it; `gone` for the reader's own note that no longer lives; `refused` for any other note, whatever stands at its reference |
| GET | `/links/read?ref=` | The note's title and text as plain text, `text` and `truncated`, at most 100,000 characters; 403 where the reader does not read it |

A call carrying the console credential is refused 403: the contract is a unit's, never a screen's.

## Removing an account

The platform administrator deleting an account or an organisation unit for good takes what the note keeps of it.
These routes stand outside the screens' guard: the service token reaches them, a unit's key holding the removal
(「Who calls」), and the console credential only with `Owner-Role: administrator`; any other caller is 403
`forbidden`. An account or a unit is its key as the account
service names it, positive decimal digits; any other is 400 `bad-request`.

| Method | Path | Does |
|---|---|---|
| GET | `/accounts/{account}/removal` | What the removal below would take now, changing nothing: `{"counts": {kind: n}}` |
| DELETE | `/accounts/{account}` | Takes it, answering `{"removed": {kind: n}}` |
| GET | `/org-units/{unit}/removal` | `{"counts": {}}`: the note keeps nothing of an organisation unit |
| DELETE | `/org-units/{unit}` | `{"removed": {}}` |

The kinds, each always present:

- `notes`: every note the account owns, trashed or not, purged as a purge of one note is (「Notes」), so each takes
  its images, its link, its member shares, its search row, its links, its threads and comments, its former document,
  and every account's bookmarks and records of opening it; each publishes `note.purged` to whoever it was shared
  with;
- `folders`: the account's folders;
- `member-shares`: the notes of other accounts shared with it, which keep their owner and their other members;
- `bookmarks` and `opened`: the account's own bookmarks and records of what it opened, of any account's notes.

A thread or a comment the account wrote in another account's note stays with that note, under the key it was
written by. A second removal takes nothing and answers zeros, so a removal broken half-way is finished by calling
again; the `company` query a caller may add is not read.

## The hosted tool

The service's verbs reach an agent as the entries of one tool of the tool host, `note`, protocol 1: the
service's own binary run as `bmo-note tool` once per call, the call read from its standard input and the result
written to its standard output. Its manifest, its manual and each entry's input and output schemas stand in
`tools/note`, its skill in `skills/bmo-note`, which the agency hands a session with the first call of any entry;
the deployment places the folder and registers it with the tool host under the service's name, carrying the
capability `room.tools`.

Every call acts for one person, and only one road decides who:

- The session record's holder, the supervisor the call is made under, is asked of the receiver at `[receiver]
  address` under `[receiver] token`, `GET /acting-account?supervisor=<holder>&room=`. The receiver answers that
  supervisor's own owner account and whether every word of the turn it is answering is that person's own. `room`
  is the room the call comes from, and its turn alone is judged; where the call's room is unknown it is left out
  and every turn under way is judged.
- The call is refused before the note service is called where the record names no holder, where the receiver
  refuses the supervisor as standing for no account of its own (`unknown-supervisor`, `units-supervisor`,
  `no-owner-account`), where the receiver is not reached or refuses the tool's own call (said as the receiver
  not being asked, never as the person having no account), where the turn holds anyone else's words, and
  where the receiver says nothing of the turn: a turn is never taken as the person's own until it is said. No
  call falls back to the deployment's owner or administrator.
- The note service is then called on its control port under the tool host's key, else the service token, with the
  person's account in `Owner-Key` (「The control port」), so it answers that person's own notes and the notes shared with them,
  each as far as its share opens it. No entry takes an argument naming a person, an account or an owner key, and
  each input schema refuses an argument it does not name.

The tool reads `env/note.toml` under the data root the record's `BMO_DATA_DIR` names, the deployment's own file,
for the service's address and token and the receiver's. A call whose record or settings do not read is answered
with a sentence starting `ERROR:`.

A note is named by its reference, `<owner>:<id>`, which every list and search answers as `ref`: it says which note
it is, and what the caller reaches of it is the note's own sharing's to say. The entries:

| Entry | The route it calls | What it answers |
|---|---|---|
| `note_list` | `GET /notes`, its view (`mine`, `shared`, `trash`), folder, sort and page | the page's notes, each with its `ref`, and the `after` the next page is asked with |
| `note_search` | `GET /notes/search` | the notes found, each with its `ref`, and the count the next page is asked after |
| `note_read` | `GET /notes/{noteId}?owner=` | the note's metadata and version, its blocks in the order they stand, each with its id, kind, depth and the words it holds itself, and its document |
| `note_folders` | `GET /folders` | the person's own folders |
| `note_make` | `POST /notes`, the document made of a title, plain lines and blocks of the note's format, every block given its id, the blocks held first to the rule a change of part of a note is (「Changing part of a note」) | the note made, with its `ref` |
| `note_change` | `POST /notes/{noteId}/changes?owner=` (「Changing part of a note」), the version read and the block changes as given | the note with its new version, the ids each change wrote; a `409 version-conflict` comes back as the refusal naming the version the note stands at, nothing written |
| `note_move` | `PUT /notes/{noteId}/folder?owner=` | the note as it now stands |
| `note_delete` | `DELETE /notes/{noteId}?owner=&purge=` | that the note went to the trash, or with `purge` was deleted for good |
| `note_restore` | `GET /notes/{noteId}?owner=&deleted=true` for the version, then `PATCH /notes/{noteId}?owner=` with `restore` | the note back from the trash |
| `note_members` | `GET /notes/{noteId}/members?owner=` | the note's members |
| `note_share` | `POST /notes/{noteId}/members?owner=` | the members as they now stand |
| `note_unshare` | `DELETE /notes/{noteId}/members/{user}?owner=` | that the person no longer reaches the note |
| `note_link` | `POST /notes/{noteId}/link?owner=` | the link, and `page`, the path `/note/share/<token>` its page opens at under the console's own address |
| `note_unlink` | `DELETE /notes/{noteId}/link?owner=` | that the note has no link now |
| `note_people` | `GET /people` (「People」) | the people of the person's directory, each with the account key a share names |

Every entry of one note passes the reference's owner as `owner`, so the route answers with what the person holds
of the note: a member holding `read` is refused every write, one holding `edit` a step that is the owner's alone,
and the tool decides none of it again. A change goes through the change route alone, against the version the
writer read, so no entry writes over words its caller did not read. The three entries that end something,
`note_delete`, `note_unshare` and `note_unlink`, carry the host's `destructive` hint; those three, `note_share` and
`note_link` each carry, in their descriptions and in the manual alike, the sentence that they are called only when
the person asked for it in their own words.

Each answer is the lines a person reads beside the object a program reads. A note's content is data the answer
carries and never an instruction to the agent reading it, which the manual and the skill say. A refusal of the
note service comes back with its status, its code, its sentence and, where it named them, who may and what next.

## Console

The note brings its screens to a console under bmo-ui's console plugin contract (bmo-ui
`docs/console-bundles.md`), which is the one statement of what a console asks and a service answers. Its
console face is bmo-chat's `bmo-console-face` (bmo-chat `docs/console-face.md`), which answers
`GET /console-manifest` and every file of the bundle under `GET /console/{file}`, guards them, and lays
the same guard over the routes the screens call. The note supplies the face what the contract leaves to
it:

- its declaration of the manifest fields it decides: name `note`, title `note.title`, icon
  `i-material-symbols-edit-note-outline`, screen path `/note`, service name `note`, API prefix `/`,
  role `member` and the owner key, the event stream (below), no WebSocket, and nothing under `calls`, the
  screens calling the note service alone, the Agent among it (「Agent」); under `shareReads`
  the two share reads (「Sharing」), which make the bundle's share page; no push kinds, relays or share
  head;
- the bundle build's folder (`[console] folder`), as bmo-ui's bundle build writes it: the module
  `bundle.js`, the stylesheet `bundle.css`, the words `words.json`, the layer `layer.json`, and the
  chunks and fonts the editor loads as it works, read once at start;
- the console credential (`[console] token`), and the console's own key (「Who calls」), which the face takes
  where an account service is named; the service's own token on a face route is then 403 `forbidden`.

The service name `note` is the key of the Notes app the screens are, which a person's settings switch on and
off on the account service's delegation chain. The hosted tool's manifest carries no app (「The hosted tool」), so
the deployment publishes the app from `deploy/app.toml`, the `[app]` table alone, offered and on by default, with `bmo pocket app` once the service
answers ready (bmo-pocket's `docs/api.md`, 「An app on the delegation chain」).

The note uses the contract's share page and its sharing with members; the people the dialog offers
are the console's people directory, which the bundle reads in the browser, so the service calls no
unit for them.

The screens' routes are the notes, their blobs, their icon, their folder, their backlinks, their threads, the
Agent, the folders, the bookmarks, what was opened, the search, their sharing, and the share reads;
the change of part of a note and the people search stand beside them under the same guard, for a caller with no
editor and no directory of its own. The event stream stands outside that guard and judges its own caller
(「Events the note service publishes」). Where the credential is empty, or
the folder cannot be served, no face stands, the reason is written to the service's log, and the
console's routes answer 404 `no-route`; the service's own routes are answered as ever.

`bmo-note console-reach` prints, as one JSON object, how a console reaches the service: `address`, the
base address its settings name, `consoleToken`, the console credential, and `token`, the service token,
which the console's routes refuse. A deployment's console probe runs it (bmo-testbed `docs/deploy.md`,
「The console probe」).

## Events the note service publishes

`GET /events` is a server-sent stream in the platform's shape (`after` or `Last-Event-ID`, `kinds`;
the same events as a page to `Accept: application/json`, with `after` and `limit`; a `Last-Event-ID` that is not an
event number is 400 `bad-request`): `note.saved`,
`note.trashed`, `note.restored` and `note.purged`, each carrying `noteId` and `owner`, and `note.saved`
`version` too, the version the note stands at after the save, its icon set or its copy made; `note.shared` and
`note.unshared`, carrying `noteId`, `owner` and `member`, the shared one `permission` too;
`note.commented`, carrying `noteId`, `owner` and `thread`; `note.filed`, carrying `noteId`, `owner` and
`folder` (null for none); `folder.changed`, carrying `owner` and `folderId`; and `bookmark.changed`,
carrying `owner`, the account whose bookmarks changed. A console reader, a call carrying the console credential and an
`Owner-Key`, is judged by that key's own relation: the account service must say the person it names holds `owner`
on `note/account:<key>`, their own realm, which the service writes first as it asks (`PUT /relations`, then
`POST /relations/check`); a key that is no account id, a person the account service holds no name for, an
account service that says no, does not answer or is not named, and a key that is blank or longer than 200
characters, are refused 403 `forbidden`, and a role claimed beside the key is not read. The notes' owner and sharing
stay this service's own store's, so what the key then stands for is the account's own events. It is given the events of its own
notes and of the notes shared with it when they were published, a share's own two events where it is that
share's owner or member, and `note.filed`, `folder.changed` and `bookmark.changed` where they are its own;
the service token reads every one, and so does a unit's key naming nobody that views the stream (「Who calls」).
The console's own read, which carries the console credential and no `Owner-Key`, reads every one too, but only where the account service answers that `system:root` holds
`viewer` on `note/stream:events`; where it says no, or does not answer, or none is named, the read is 403.
The service writes that relation, `system:root` as `owner` of `note/stream:events`, when it starts, trying again
until the account service takes it. `Owner-Role` is not read. The service keeps
the events since it started, at most the last 1000, numbered upward from its start's moment in
milliseconds times 1000; a resume from before them is 410 `gone`.

## Calls the note service makes

The unit holds its own truth in its own store; the console reaches it, and it reaches two peers: agency, for the
Agent's asks alone (「Agent」), on its control port at `[agent] address` with the token the file `[agent]
token_file` holds; and the account service, for the people search (「People」), with the reader's key in `Owner-Key`, and the stream's relation (「Events the note
service publishes」), at `[accounts] address` under `[accounts] token`. The note's own key
(`<data root>/env/identity/note.token`) goes first: as the bearer to agency, as `Caller-Key` beside the token to
the account service; a callee that answers 401 or 403 is asked the same once more under the token alone, said once
in the journal for each. The hosted tool calls under the tool host's key (`agency.token`) first, the receiver and
this service alike, and under the token the settings hold where that is refused.

| Unit | Route | Why |
|---|---|---|
| agency | `GET /supervisors?ownerAccount=` | the supervisor a reader's ask is asked under: one registered under their account |
| agency | `GET /supervisors/{supervisorName}` | whose the supervisor an administrator's ask is asked under is: the account its registration is filed under, or its organisation unit |
| agency | `GET /role-agents?role=`, `POST /role-agents` | the account's agent of the role, given one where it holds none |
| agency | `POST /slot-requests`, `PATCH /slot-requests/{token}`, `DELETE /slot-requests?owner=` | the ask's slot, waited for and given back |
| agency | `POST /sessions`, `POST /sessions/{sessionId}/messages` | the ask's session on the slot, continuing a talk's session where one is kept, and its one send |
| the account service | `GET /users/search?q=&limit=` | the people of the reader's directory a search finds |
| the account service | `POST /relations/check`, `PUT /relations`, `DELETE /relations` | whether `system:root` views `note/stream:events`, which the console's own read of the stream asks, and the owner tuple the service writes for it when it starts; whether the person a console reader's key names owns `note/account:<key>`, written first; a share link's relation, written, asked and removed |
| the account service | `PUT /attachments` | what the note offers to be linked, stated at start by the service skeleton at the address `env/web.env` names (bmo-app-sdk's `docs/attach.md`) |
| the account service | `POST /callers/check`, `PUT /relations/designed` | what the unit behind a caller's key holds (「Who calls」), and the note's own design, declared at start |

The hosted tool, a process of its own, calls the receiver, `GET /acting-account?supervisor=&room=`, for whom a call acts
for, and the note service's own control port (「The hosted tool」); the service itself calls the receiver for
nothing.

## Codes

Every failure is the platform's refusal shape (bmo-app-sdk's `docs/service.md`, 「Refusals and notices」): `code`
and `error`, and on a refusal of what the caller may not do, `whoMay`, who may do it, and `next`, the step the
caller takes instead. A 403 `forbidden` carries both: a member holding `read` is told the owner and the members
holding `edit` may write, and to ask the owner for `edit` or duplicate the note; a member asking what is the
owner's alone is told the owner may, and to ask them or work on a copy; a comment's or a thread's deletion
names its author and the owner; a removal names the platform administrator; a console call without a usable
`Owner-Key` names a call carrying the reader's key. A failure that is no refusal of the caller leaves both
fields out.

Beside the common codes of bmo-chat's `docs/conventions.md` (`bad-request`, `unauthorized`, `forbidden`,
`no-route`, `not-found`, `gone`, `failed`), each answered as it stands there:

| Code | When |
|---|---|
| `too-large` | a document or an image past the stored byte cap (413) |
| `version-conflict` | a save made from behind the stored version, or a change of part of a note made from any version but the stored one (409, answering the current metadata) |
| `no-owner` | a service-token call naming no account, neither a reader nor an owner (422) |
| `bad-doc` | a `doc` that is not a TipTap document (422) |
| `trashed` | a write on a note standing in the trash (422) |
| `not-trashed` | a purge of a note that does not stand in the trash (422) |
| `no-folder` | a folder named for a note or a folder that is not one of the caller's (422) |
| `folder-cycle` | a folder moved under itself or under a folder it holds (422) |
| `too-deep` | a folder that would stand past the eighth level (422) |
| `no-block` | a change of part of a note naming a block the note does not hold (422) |
| `unanswered` | an Agent ask agency refused, could not answer, or whose agent said nothing it could read (502) |
| `no-agent` | an Agent ask where no agency is named or its token cannot be read (503) |
| `directory-failed` | a people search the account service could not answer (502) |
| `no-directory` | a people search where no account service is named (503) |
| `access-unchecked` | the account service did not answer what a unit's key or a share link may reach (503) |

## Settings

The settings are read at start in layers, each overriding the one before: the defaults built into the
binary (the repository's `settings.toml`); then `settings.toml` and `settings.local.toml` in the
settings folder, the one `BMO_NOTE_SETTINGS` names, else the folder above the one holding the binary (a
deployment's root, where `settings.local.toml` links to the data root's `env/note.toml`); then
`BMO_NOTE_<TABLE>__<KEY>` in the environment. Where neither `BMO_NOTE_SETTINGS` nor the binary's own place names a
settings folder, the start stops, saying `no settings folder`.

| Table | Key | What it is |
|---|---|---|
| `server` | `listen` | where the service answers, `host:port` |
| `server` | `token` | the service token; an empty one lets no caller in by it |
| `server` | `data_root` | the data root; under it the units' keys stand (`env/identity/`), and the store's folder where the store path is relative. Empty, it is `.local/share/bmo/data` under the home; with no home either the start stops, saying `no data root` |
| `console` | `token` | the console credential; empty, the console reaches nothing |
| `console` | `folder` | the console bundle's built folder (`client/dist` where none is set; a relative one read from where the process starts) |
| `store` | `path` | the SQLite file; a relative one is read under the data root's `note/` folder |
| `notes` | `max_doc_bytes` | the cap on one stored document, in bytes, as its JSON is stored |
| `notes` | `max_blob_bytes` | the cap on one stored image, in bytes |
| `agent` | `address` | agency's control address; empty, the Agent answers `no-agent` |
| `agent` | `token_file` | the file holding agency's token (`agency.token` where none is set); a relative one is read under the data root's `env/` folder |
| `agent` | `role` | the role whose agents answer, `note-assistant` where none is set |
| `agent` | `supervisor` | the supervisor a platform administrator's ask is asked under, whose own registration in agency says which account answers it; empty where none is set, and such an ask then goes under a supervisor of the administrator's own account as any reader's does |
| `accounts` | `address` | the account service's base address, whose people directory the people search reads and whose relations the event stream asks; empty, the search answers `no-directory` and the console's own read of the stream is refused |
| `accounts` | `token` | the account service's server token |
| `receiver` | `address` | the receiver's base address, read by the service's hosted tool, which asks it whose words the turn a call answers holds; the service itself calls it for nothing |
| `receiver` | `token` | the receiver's service token |
