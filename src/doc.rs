//! A note's document as the service reads it (`docs/design.md`, 「What a note is」): the ProseMirror JSON of
//! one TipTap document, a `doc` node holding a `title` node and the note's blocks. A writer sends it whole, or
//! names the blocks it changes by their ids; the service checks its shape, and derives from it the note's
//! title, its plain text for search, the notes it links and the comment threads its marks anchor. The
//! service's own writes are a copy's title written into its title node, the comment marks taken off, and a
//! change of blocks laid on the stored document.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::error::ApiError;
use crate::model::{KEY_MAX, TITLE_MAX, valid_id};
use crate::wire::{BlockChange, NoteBlock};

/// The node types that stand inside a line of words; every other node is a block.
const INLINE: [&str; 3] = ["text", "mention", "hardBreak"];

/// The kinds of block that carry an id in their `block` attribute, as the editor gives them: every block a line
/// of the note stands for, and the lists around them.
const BLOCK_TYPES: [&str; 12] = [
  "paragraph",
  "heading",
  "blockquote",
  "codeBlock",
  "horizontalRule",
  "image",
  "table",
  "bulletList",
  "orderedList",
  "taskList",
  "listItem",
  "taskItem",
];

/// The parts of a table, which stand only inside the kind before them: a row in a table, a cell in a row.
const TABLE_PARTS: [&str; 3] = ["tableRow", "tableHeader", "tableCell"];

/// The marks the note's editor holds; text carrying any other opens as no document at all, and the next save would
/// write that empty document over the note.
const MARKS: [&str; 7] = ["link", "bold", "italic", "strike", "underline", "code", "comment"];

/// The kinds that stand only inside one kind of parent, each with the parents it stands in; every other kind of a
/// block stands anywhere but inside those parents, which hold their own kinds alone.
const HELD_BY: [(&str, &[&str]); 5] = [
  ("listItem", &["bulletList", "orderedList"]),
  ("taskItem", &["taskList"]),
  ("tableRow", &["table"]),
  ("tableHeader", &["tableRow"]),
  ("tableCell", &["tableRow"]),
];

/// The attribute a block's id stands in.
const BLOCK_ATTR: &str = "block";

/// Every block of the document in the order it stands, each at its depth with its id and the words it holds
/// itself: how a reader without an editor reads the note and names what it changes.
pub fn blocks(doc: &Value) -> Vec<NoteBlock> {
  let mut found = Vec::new();
  for node in children(doc).iter().filter(|node| kind(node) != "title") {
    blocks_of(node, 0, &mut found);
  }
  found
}

/// A block and the blocks inside it; a node of another kind — a table's row or cell — is walked through, its
/// blocks standing at its own depth.
fn blocks_of(node: &Value, depth: usize, found: &mut Vec<NoteBlock>) {
  if INLINE.contains(&kind(node)) {
    return;
  }
  let nodes = children(node);
  let inner = if BLOCK_TYPES.contains(&kind(node)) {
    let text = if nodes.iter().any(|child| INLINE.contains(&kind(child))) {
      words_of(node)
    } else {
      String::new()
    };
    found.push(NoteBlock {
      block: attr(node, BLOCK_ATTR).unwrap_or_default().to_owned(),
      kind: kind(node).to_owned(),
      depth,
      text,
    });
    depth + 1
  } else {
    depth
  };
  for child in nodes {
    blocks_of(child, inner, found);
  }
}

/// Why a change of blocks does not land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeRefusal {
  /// No block of this id stands where the change names it.
  NoBlock(String),
  /// A node given is no block of a document: the sentence says which and why.
  BadNode(String),
}

/// The document with `changes` laid on it in order and its title node holding `title` where one is given,
/// beside the ids of the blocks each change wrote. A node given keeps no id of its own: a replacing node takes
/// the id of the block it replaces, and every other block it holds or an insert brings takes a fresh one from
/// `fresh`, as does any block of the document still holding none or repeating an earlier one.
pub fn changed(
  doc: &Value,
  title: Option<&str>,
  changes: &[BlockChange],
  fresh: &mut dyn FnMut() -> String,
) -> Result<(Value, Vec<Vec<String>>), ChangeRefusal> {
  let mut doc = match title {
    Some(title) => titled(doc, title),
    None => doc.clone(),
  };
  let mut written = Vec::with_capacity(changes.len());
  for change in changes {
    written.push(change_one(&mut doc, change, fresh)?);
  }
  mark_blocks(&mut doc, &mut BTreeSet::new(), fresh);
  Ok((doc, written))
}

fn change_one(
  doc: &mut Value,
  change: &BlockChange,
  fresh: &mut dyn FnMut() -> String,
) -> Result<Vec<String>, ChangeRefusal> {
  match change {
    BlockChange::Replace { block, node } => {
      let mut node = given_block(node, fresh)?;
      set_block_id(&mut node, block);
      let (siblings, at, parent) =
        place_of(doc, block).ok_or_else(|| ChangeRefusal::NoBlock(block.clone()))?;
      fits(&node, &parent)?;
      siblings[at] = node;
      Ok(vec![block.clone()])
    }
    BlockChange::Remove { block } => {
      let (siblings, at, _) = place_of(doc, block).ok_or_else(|| ChangeRefusal::NoBlock(block.clone()))?;
      siblings.remove(at);
      Ok(Vec::new())
    }
    BlockChange::Insert {
      before,
      after,
      nodes,
    } => {
      let nodes = nodes.iter().map(|node| given_block(node, fresh)).collect::<Result<Vec<_>, _>>()?;
      let ids = nodes.iter().filter_map(|node| attr(node, BLOCK_ATTR).map(str::to_owned)).collect();
      let (siblings, at, parent) = match (before, after) {
        (Some(_), Some(_)) => {
          return Err(ChangeRefusal::BadNode(
            "An insert names at most one of before and after.".to_owned(),
          ));
        }
        (Some(block), None) => place_of(doc, block).ok_or_else(|| ChangeRefusal::NoBlock(block.clone()))?,
        (None, Some(block)) => {
          let (siblings, at, parent) =
            place_of(doc, block).ok_or_else(|| ChangeRefusal::NoBlock(block.clone()))?;
          (siblings, at + 1, parent)
        }
        (None, None) => {
          let siblings = doc
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| ChangeRefusal::BadNode("The stored document holds no blocks.".to_owned()))?;
          let end = siblings.len();
          (siblings, end, "doc".to_owned())
        }
      };
      for node in &nodes {
        fits(node, &parent)?;
      }
      siblings.splice(at..at, nodes);
      Ok(ids)
    }
  }
}

/// A node a change brings, checked to be a block and given fresh ids throughout, its own included where it is
/// of a kind that carries one.
fn given_block(node: &Value, fresh: &mut dyn FnMut() -> String) -> Result<Value, ChangeRefusal> {
  let kind = node.get("type").and_then(Value::as_str).ok_or_else(|| {
    ChangeRefusal::BadNode("A node given is not an object with a string type.".to_owned())
  })?;
  if kind == "doc" || kind == "title" || INLINE.contains(&kind) {
    return Err(ChangeRefusal::BadNode(format!(
      "A node of type {kind} is no block; a change brings blocks."
    )));
  }
  known_throughout(node)?;
  let mut node = node.clone();
  refresh_ids(&mut node, fresh);
  Ok(node)
}

/// Why blocks a writer puts at the top of a new note could not stand there, by the same rule a change of part of
/// a note is held to; none where they all can.
pub fn unfit_blocks(nodes: &[Value]) -> Option<String> {
  nodes
    .iter()
    .try_for_each(|node| {
      if kind(node) == "doc" || kind(node) == "title" || INLINE.contains(&kind(node)) {
        return Err(ChangeRefusal::BadNode(format!(
          "A node of type {} is no block; a note is made of blocks.",
          kind(node)
        )));
      }
      known_throughout(node)?;
      fits(node, "doc")
    })
    .err()
    .map(|refusal| match refusal {
      ChangeRefusal::BadNode(why) => why,
      ChangeRefusal::NoBlock(id) => format!("No block {id} stands there."),
    })
}

/// Refuses a node holding, at any depth, a kind or a mark the note's format does not hold.
fn known_throughout(node: &Value) -> Result<(), ChangeRefusal> {
  let kind = kind(node);
  if !(BLOCK_TYPES.contains(&kind) || TABLE_PARTS.contains(&kind) || INLINE.contains(&kind)) {
    return Err(ChangeRefusal::BadNode(format!(
      "A node of type {kind:?} is none the note holds; a change brings the note's own kinds of block."
    )));
  }
  let marks = node.get("marks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
  if let Some(mark) = marks.iter().map(self::kind).find(|mark| !MARKS.contains(mark)) {
    return Err(ChangeRefusal::BadNode(format!(
      "A mark of type {mark:?} is none the note holds; text carries the note's own marks alone."
    )));
  }
  children(node).iter().try_for_each(known_throughout)
}

/// Refuses a block put where its kind cannot stand: an item outside its list, a part of a table outside the kind
/// it belongs in, or any other block inside a list or a table's frame, at the place it is put and inside it.
fn fits(node: &Value, parent: &str) -> Result<(), ChangeRefusal> {
  let kind = kind(node);
  if INLINE.contains(&kind) {
    return Ok(());
  }
  let stands = match HELD_BY.iter().find(|(held, _)| *held == kind) {
    Some((_, parents)) => parents.contains(&parent),
    None => !HELD_BY.iter().any(|(_, parents)| parents.contains(&parent)),
  };
  if !stands {
    return Err(ChangeRefusal::BadNode(format!(
      "A block of type {kind} cannot stand inside a {parent}."
    )));
  }
  children(node).iter().try_for_each(|child| fits(child, kind))
}

fn refresh_ids(node: &mut Value, fresh: &mut dyn FnMut() -> String) {
  if BLOCK_TYPES.contains(&kind(node)) {
    set_block_id(node, &fresh());
  }
  if let Some(nodes) = node.get_mut("content").and_then(Value::as_array_mut) {
    for child in nodes {
      refresh_ids(child, fresh);
    }
  }
}

fn set_block_id(node: &mut Value, id: &str) {
  let Some(object) = node.as_object_mut() else {
    return;
  };
  let attrs = object.entry("attrs").or_insert_with(|| Value::Object(Map::new()));
  if !attrs.is_object() {
    *attrs = Value::Object(Map::new());
  }
  if let Some(attrs) = attrs.as_object_mut() {
    attrs.insert(BLOCK_ATTR.to_owned(), Value::String(id.to_owned()));
  }
}

/// The sibling list the block of `id` stands in, its place there, and the kind of the node holding the list.
fn place_of<'a>(node: &'a mut Value, id: &str) -> Option<(&'a mut Vec<Value>, usize, String)> {
  let parent = kind(node).to_owned();
  let nodes = node.get_mut("content")?.as_array_mut()?;
  let here = nodes
    .iter()
    .position(|child| kind(child) != "text" && attr(child, BLOCK_ATTR) == Some(id));
  match here {
    Some(at) => Some((nodes, at, parent)),
    None => {
      let inside = nodes.iter().position(|child| block_of(child, id).is_some())?;
      place_of(&mut nodes[inside], id)
    }
  }
}

/// The document with every block of a kind that carries an id holding one, ids from `fresh` given where a block
/// holds none or repeats one met before it.
pub fn marked(doc: &Value, fresh: &mut dyn FnMut() -> String) -> Value {
  let mut doc = doc.clone();
  mark_blocks(&mut doc, &mut BTreeSet::new(), fresh);
  doc
}

/// Gives every block of a kind that carries an id one, where it holds none or repeats one met before it.
fn mark_blocks(node: &mut Value, seen: &mut BTreeSet<String>, fresh: &mut dyn FnMut() -> String) {
  if BLOCK_TYPES.contains(&kind(node)) {
    match attr(node, BLOCK_ATTR).filter(|id| !id.is_empty()) {
      Some(id) if !seen.contains(id) => {
        seen.insert(id.to_owned());
      }
      _ => {
        let id = fresh();
        set_block_id(node, &id);
        seen.insert(id);
      }
    }
  }
  if let Some(nodes) = node.get_mut("content").and_then(Value::as_array_mut) {
    for child in nodes {
      mark_blocks(child, seen, fresh);
    }
  }
}

/// What a document says, as the service keeps it beside the document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Derived {
  /// The title node's words, else the first line of words the blocks hold, at most `TITLE_MAX` characters.
  pub title: String,
  /// Every block's words, one line a block, the blocks holding none left out.
  pub text: String,
  /// The notes the document links to, each by its owner's key and its id, each once.
  pub links: BTreeSet<(String, String)>,
}

/// A document as a write hands it: refused `bad-doc` where it is not one object of type `doc` holding an
/// array of nodes, each an object with a string type; its stored bytes refused `too-large` past `max`.
pub fn checked(doc: &Value, max: usize) -> Result<Vec<u8>, ApiError> {
  if !is_document(doc) {
    return Err(ApiError::bad_doc(
      "The doc is not a TipTap document: an object of type doc holding an array of nodes.",
    ));
  }
  let bytes = serde_json::to_vec(doc).map_err(|why| ApiError::bad_doc(why.to_string()))?;
  if bytes.len() > max {
    return Err(ApiError::too_large(max));
  }
  Ok(bytes)
}

/// Whether a value has the shape of a document: a `doc` node whose content is an array of typed nodes.
pub fn is_document(doc: &Value) -> bool {
  doc.get("type").and_then(Value::as_str) == Some("doc")
    && doc
      .get("content")
      .and_then(Value::as_array)
      .is_some_and(|nodes| nodes.iter().all(|node| node.get("type").and_then(Value::as_str).is_some()))
}

/// The document stored bytes hold, where they hold one of this format; otherwise why they do not.
pub fn parsed(bytes: &[u8]) -> Result<Value, String> {
  let doc: Value =
    serde_json::from_slice(bytes).map_err(|why| format!("the bytes are not JSON ({why})."))?;
  if is_document(&doc) {
    Ok(doc)
  } else {
    Err("the JSON is not a TipTap document.".to_owned())
  }
}

/// The sentence saying a note's stored document does not read, with why.
pub fn unread(note: &str, why: &str) -> String {
  format!(
    "The stored document of note {note} does not read: {why} A document of the earlier editor is the \
     migration's to convert."
  )
}

/// What a document says: its title, its plain text and its links.
pub fn derived(doc: &Value) -> Derived {
  let nodes = children(doc);
  let own_title = nodes
    .iter()
    .find(|node| kind(node) == "title")
    .map(|node| one_line(&words_of(node)))
    .unwrap_or_default();
  let mut lines = Vec::new();
  for node in nodes.iter().filter(|node| kind(node) != "title") {
    lines_of(node, &mut lines);
  }
  let lines: Vec<String> = lines.into_iter().filter(|line| !line.trim().is_empty()).collect();
  let title = if own_title.is_empty() {
    lines
      .first()
      .map(|line| one_line(line.lines().next().unwrap_or("")))
      .unwrap_or_default()
  } else {
    own_title
  };
  let mut links = BTreeSet::new();
  links_of(doc, &mut links);
  Derived {
    title: title.chars().take(TITLE_MAX).collect(),
    text: lines.join("\n"),
    links,
  }
}

/// The thread ids the document's comment marks carry.
pub fn threads(doc: &Value) -> BTreeSet<String> {
  let mut found = BTreeSet::new();
  threads_of(doc, &mut found);
  found
}

/// The document with its title node holding `title` alone, made first where it holds none.
pub fn titled(doc: &Value, title: &str) -> Value {
  let mut doc = doc.clone();
  let title_node = if title.is_empty() {
    serde_json::json!({ "type": "title" })
  } else {
    serde_json::json!({ "type": "title", "content": [{ "type": "text", "text": title }] })
  };
  if let Some(nodes) = doc.get_mut("content").and_then(Value::as_array_mut) {
    match nodes.iter().position(|node| kind(node) == "title") {
      Some(at) => nodes[at] = title_node,
      None => nodes.insert(0, title_node),
    }
  }
  doc
}

/// The document with every comment mark taken off: what a copy and a share link are given.
pub fn without_comments(doc: &Value) -> Value {
  let mut doc = doc.clone();
  strip_comments(&mut doc);
  doc
}

fn strip_comments(node: &mut Value) {
  let Some(object) = node.as_object_mut() else {
    return;
  };
  if let Some(marks) = object.get_mut("marks").and_then(Value::as_array_mut) {
    marks.retain(|mark| kind(mark) != "comment");
    if marks.is_empty() {
      object.remove("marks");
    }
  }
  if let Some(nodes) = object.get_mut("content").and_then(Value::as_array_mut) {
    nodes.iter_mut().for_each(strip_comments);
  }
}

/// The most characters a line bookmark's words hold.
pub const LINE_WORDS_MAX: usize = 300;

/// The words the block whose `block` attribute is `id` holds, its lines laid on one line and cut to
/// `LINE_WORDS_MAX` characters; none where no block of that id stands (`docs/design.md`, 「Bookmarks」).
pub fn block_words(doc: &Value, id: &str) -> Option<String> {
  let block = block_of(doc, id)?;
  let mut lines = Vec::new();
  lines_of(block, &mut lines);
  Some(one_line(&lines.join(" ")).chars().take(LINE_WORDS_MAX).collect())
}

fn block_of<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
  if kind(node) != "text" && attr(node, "block") == Some(id) {
    return Some(node);
  }
  children(node).iter().find_map(|child| block_of(child, id))
}

fn kind(node: &Value) -> &str {
  node.get("type").and_then(Value::as_str).unwrap_or("")
}

fn children(node: &Value) -> &[Value] {
  node.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn attrs(node: &Value) -> Option<&Map<String, Value>> {
  node.get("attrs").and_then(Value::as_object)
}

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a str> {
  attrs(node)?.get(name)?.as_str()
}

/// The words of one line: its text, a note link's title, a hard break as a line break.
fn words_of(node: &Value) -> String {
  match kind(node) {
    "text" => node.get("text").and_then(Value::as_str).unwrap_or("").to_owned(),
    "mention" => attr(node, "label").unwrap_or("").to_owned(),
    "hardBreak" => "\n".to_owned(),
    _ => children(node).iter().map(words_of).collect(),
  }
}

/// Every line of words a block holds: the block itself where it holds words, else each block inside it.
fn lines_of(node: &Value, lines: &mut Vec<String>) {
  let nodes = children(node);
  if nodes.iter().any(|child| INLINE.contains(&kind(child))) {
    lines.push(words_of(node));
    return;
  }
  for child in nodes {
    lines_of(child, lines);
  }
}

fn links_of(node: &Value, links: &mut BTreeSet<(String, String)>) {
  if kind(node) == "mention"
    && let (Some(id), Some(owner)) = (attr(node, "id"), attr(node, "owner"))
    && valid_id(id)
    && !owner.is_empty()
    && owner.chars().count() <= KEY_MAX
  {
    links.insert((owner.to_owned(), id.to_owned()));
  }
  for child in children(node) {
    links_of(child, links);
  }
}

fn threads_of(node: &Value, found: &mut BTreeSet<String>) {
  for mark in node.get("marks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
    if kind(mark) == "comment"
      && let Some(thread) = attr(mark, "thread")
    {
      found.insert(thread.to_owned());
    }
  }
  for child in children(node) {
    threads_of(child, found);
  }
}

/// Words laid on one line: every run of white space, line breaks and control characters among it, one
/// space, the ends trimmed.
fn one_line(words: &str) -> String {
  words
    .split(|ch: char| ch.is_whitespace() || ch.is_control())
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}
