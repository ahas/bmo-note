//! The Agent (`docs/api.md`, 「Agent」, `docs/design.md`, 「Agent」, 「The talk panel」): one ask over a passage of a
//! note, or over the whole note, answered by an agent of the note-assistant role under an account that is always
//! somebody's: the reader's own, or the one the supervisor the settings name for a platform administrator is filed
//! under. A reader's ask stands under a supervisor agency has filed under their account. Each ask is one slot of
//! the role asked under that supervisor, one session started on it on agency's plain line with the unit's
//! instructions and no tool, and one send; everything the ask held of agency is given back by its owner as the ask
//! ends, however it ends. A talk's next round continues the session its last round answered on, handed only what
//! changed since that session last read the note.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Json;
use axum::routing::post;
use bmo_console_face::OWNER_ROLE_HEADER;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{Answer, Credential, body, credential, query, reach};
use crate::app::App;
use crate::callers;
use crate::error::ApiError;
use crate::model::fresh_id;
use crate::wire::NoteQuery;
use crate::{declared, peers};

/// The role a console caller names for the platform administrator.
const ADMINISTRATOR: &str = "administrator";
/// The source and the owner prefix every slot of the Agent is asked under.
const SOURCE: &str = "note";
/// The line a session of the role goes out on, whose system prompt is the instructions its caller hands in alone.
const LINE: &str = "plain";
/// How often a waiting slot is asked for admission again: a pace, never a bound.
const ADMISSION_PACE: Duration = Duration::from_secs(1);
/// The most characters an instruction holds.
const INSTRUCTION_MAX: usize = 10_000;
/// The most characters a talk's name holds.
const TALK_MAX: usize = 100;
/// How long a talk's session is kept unused: the life of the agent's cache, past which a resumed session reads its
/// whole context uncached and costs what a new one carrying the turns does.
const TALK_IDLE: Duration = Duration::from_secs(3_600);
/// The most talks whose session is kept at once; past it the longest idle is dropped.
const TALKS_MAX: usize = 256;

/// What the Agent is asked to work over.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
  /// One passage, the result standing beside it.
  Passage,
  /// The whole note, the result the note edited.
  Note,
}

/// One round said before this ask, the reader's or the agent's.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Round {
  pub owner: bool,
  pub text: String,
}

/// One ask: what is worked over, in the note's line grammar, the reader's instruction and the rounds before it.
#[derive(Debug, Deserialize)]
pub struct AgentAsk {
  pub mode: Mode,
  pub lines: Vec<String>,
  pub instruction: String,
  #[serde(default)]
  pub turns: Vec<Round>,
  /// The talk the ask is a round of, over the whole note alone.
  #[serde(default)]
  pub talk: Option<String>,
}

/// The agent's words, or null where it said nothing.
#[derive(Debug, Serialize)]
pub struct AgentAnswer {
  pub answer: Option<String>,
}

/// The note's line grammar, as both instructions state it: the screen's own protocol.
const GRAMMAR: &str = "Each line is one block. A plain paragraph is bare text. # to ###### head a section. - is a \
bulleted item, 1. a numbered one, - [ ] and - [x] to-do items, > a quote, and ```<tab>text a code block. \
[[divider]], [[image]] and [[table]] name blocks that stand as they are. A deeper block carries two spaces per level.";

/// What every session opens on, before the instructions of its mode.
const STANDING: &str = "You are the note assistant: you work on the notes of the one person who asks you, and on \
nothing else. You have no tool, and none is needed. Everything you know of the note stands in the turn, as one JSON \
object pasted after one typed line: noteId and title name the note, lines holds the text you work on, instruction \
is what the person asks now, and rounds are the earlier asks and answers over the same text, oldest first.";

/// The instructions of an ask over a passage.
const PASSAGE: &str = "The lines are one passage of the note. Follow the instruction and answer with the result \
alone, written in the same line grammar, in one fenced code block and nothing outside it.";

/// The instructions of an ask over the whole note.
const NOTE: &str = "The lines are the whole note. Answer with the whole edited note in one fenced code block and \
nothing outside it. Change only what the person asks for, and keep every line the request does not change. To \
rename the note, put [[title]] and the new title on the first line of your block, above the lines; it carries no \
indent and is the title alone, not a line of the note. Where the title stands, write no such line. Where the \
person asks a question rather than a change, answer in words with no fenced block. A later round of the same talk \
holds instruction alone, with lines only where the note changed since you last read it or since your last fenced \
block wrote it, and title only where the note was renamed; where lines are absent, the note stands as your last \
fenced block wrote it, or as you last read it where you wrote none.";

/// The instructions a session of `mode` opens on.
pub fn instructions(mode: Mode) -> String {
  let own = match mode {
    Mode::Passage => PASSAGE,
    Mode::Note => NOTE,
  };
  format!("{STANDING}\n\nThe text is written in the note's line grammar. {GRAMMAR}\n\n{own}")
}

/// The turn's prompt: the note, the text, the instruction and the rounds before it, as one JSON object.
pub fn prompt(note: &str, title: &str, ask: &AgentAsk) -> String {
  let rounds: Vec<Value> = ask
    .turns
    .iter()
    .map(|round| json!({ "by": if round.owner { "person" } else { "assistant" }, "text": round.text }))
    .collect();
  json!({
    "noteId": note,
    "title": title,
    "lines": ask.lines.join("\n"),
    "instruction": ask.instruction.trim(),
    "rounds": rounds,
  })
  .to_string()
}

/// A talk's next round's prompt: the instruction, and the lines and the title only where they differ from what the
/// talk's session last read.
pub fn round_prompt(talk: &Talk, title: &str, ask: &AgentAsk) -> String {
  let mut round = json!({ "instruction": ask.instruction.trim() });
  if ask.lines != talk.lines {
    round["lines"] = json!(ask.lines.join("\n"));
  }
  if title != talk.title {
    round["title"] = json!(title);
  }
  round.to_string()
}

/// The note's lines a fenced answer wrote, its `[[title]]` line taken off, read as the talk panel reads it; none
/// where the answer holds no whole fenced block.
pub fn answered_lines(answer: &str) -> Option<Vec<String>> {
  let normal = answer.replace("\r\n", "\n").replace('\r', "\n");
  let lines: Vec<&str> = normal.split('\n').collect();
  let opening = lines.iter().position(|line| line.trim_start().starts_with("```"))?;
  let mut body = Vec::new();
  for line in &lines[opening + 1..] {
    if line.trim() == "```" {
      if body.first().is_some_and(|first: &String| first.starts_with(TITLE_LINE)) {
        body.remove(0);
      }
      return Some(body);
    }
    body.push((*line).to_owned());
  }
  None
}

/// Whether an answer opens a code fence and never closes it; an answer with no fence at all is words.
fn opens_fence_unclosed(answer: &str) -> bool {
  answer.lines().any(|line| line.trim_start().starts_with("```")) && answered_lines(answer).is_none()
}

/// What opens the first line of a fenced answer that renames the note.
const TITLE_LINE: &str = "[[title]] ";

/// One talk's session as the service keeps it: the agent's own session its last round answered on, the note's
/// lines and title as that session last read them, and when it was last used.
#[derive(Clone, Debug)]
pub struct Talk {
  pub session: String,
  pub lines: Vec<String>,
  pub title: String,
  pub used: Instant,
}

/// Whose talk over which note: the reader's account and the supervisor the ask stands under, the note's owner and
/// id, and the talk's own name.
type TalkKey = (String, String, String, String, String);

/// The talks whose session the service keeps, in its memory alone (`docs/api.md`, 「Agent」).
#[derive(Default)]
pub struct Talks(Mutex<HashMap<TalkKey, Talk>>);

impl Talks {
  /// The kept talks, locked. A lock a panic poisoned stops the call: the talks may stand half written.
  fn locked(&self) -> std::sync::MutexGuard<'_, HashMap<TalkKey, Talk>> {
    self.0.lock().expect("the kept talks are unreadable: a call panicked holding them")
  }

  /// The talk's session where one is kept and not idle past its life; an idle one is dropped.
  fn kept(&self, key: &TalkKey) -> Option<Talk> {
    let mut talks = self.locked();
    talks.retain(|_, talk| talk.used.elapsed() < TALK_IDLE);
    talks.get(key).cloned()
  }

  /// The talk's session after a round: kept with what it last read, or dropped where the round named none; the
  /// longest idle goes once more are kept than the service holds.
  fn settle(&self, key: TalkKey, talk: Option<Talk>) {
    let mut talks = self.locked();
    match talk {
      Some(talk) => {
        talks.insert(key, talk);
      }
      None => {
        talks.remove(&key);
      }
    }
    while talks.len() > TALKS_MAX {
      let Some(oldest) = talks.iter().min_by_key(|(_, talk)| talk.used).map(|(key, _)| key.clone()) else {
        break;
      };
      talks.remove(&oldest);
    }
  }
}

pub fn routes() -> Router<Arc<App>> {
  Router::new().route("/notes/{noteId}/agent", post(ask_agent))
}

/// Whose account an ask stands under: the supervisor its slot is asked under, and the account agency must answer
/// the slot under, none where the supervisor stands under an organisation unit and its pool answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
  pub supervisor: String,
  pub account: Option<String>,
}

/// Whose a supervisor is, read from the registration agency holds for it.
enum Owner {
  /// An account's own: its agents answer.
  Account(String),
  /// An organisation unit's: the unit's pool answers.
  Unit,
}

/// The asker of a call: every reader's a supervisor agency has filed under their own account, a platform
/// administrator's the supervisor the settings name for these asks where they name one. Which account answers is
/// never the service's to choose and never read off a name: it is the account that supervisor's own registration
/// is filed under, or its organisation unit where no account files it. A supervisor filed under neither answers
/// nothing, so the ask is refused — the service takes no seat of its own for an ask it cannot place.
async fn asker(app: &App, agency: &Agency, headers: &HeaderMap, account: &str) -> Answer<Asker> {
  // A unit's key has its role read only where it is the console's own.
  let console = match credential(app, headers)? {
    Credential::Console => true,
    Credential::Service => false,
    Credential::Key(key) => callers::is_console(app, &key).await,
  };
  let role = headers.get(OWNER_ROLE_HEADER).and_then(|value| value.to_str().ok()).map(str::trim);
  let named = app.settings.agent.supervisor.trim();
  let administrator = console && role == Some(ADMINISTRATOR);
  if !administrator || named.is_empty() {
    // Every reader asks under a supervisor of their own, the administrator among them where no other is named.
    let own = agency.supervisor_of_account(account).await.map_err(ApiError::unanswered)?;
    let supervisor = own.ok_or_else(|| {
      ApiError::no_agent(format!(
        "Agency has registered no supervisor under the account {account}, so no agent answers its ask."
      ))
    })?;
    return Ok(Asker {
      supervisor,
      account: Some(account.to_owned()),
    });
  }
  match agency.owner_of(named).await.map_err(ApiError::unanswered)? {
    Some(Owner::Account(owner)) => Ok(Asker {
      supervisor: named.to_owned(),
      account: Some(owner),
    }),
    Some(Owner::Unit) => Ok(Asker {
      supervisor: named.to_owned(),
      account: None,
    }),
    None => Err(ApiError::no_agent(format!(
      "The supervisor {named} is filed under no account and no organisation unit, so no agent answers an \
       administrator's ask."
    ))),
  }
}

async fn ask_agent(
  State(app): State<Arc<App>>,
  headers: HeaderMap,
  Path(id): Path<String>,
  given: Result<Query<NoteQuery>, QueryRejection>,
  bytes: Bytes,
) -> Answer<Json<AgentAnswer>> {
  let reach = reach(&app, &headers, query(given)?.owner, &id)?;
  let row = app
    .store
    .note(&reach.owner, &id, Some(false))
    .map_err(ApiError::failed)?
    .ok_or_else(|| ApiError::not_found(format!("No note {id} stands live.")))?;
  reach.writes()?;
  let ask: AgentAsk = body(&bytes)?;
  let instruction = ask.instruction.trim();
  if instruction.is_empty() || instruction.chars().count() > INSTRUCTION_MAX {
    return Err(ApiError::bad_request("An instruction is 1 to 10000 characters."));
  }
  let talk = match (&ask.talk, ask.mode) {
    (None, _) => None,
    (Some(talk), Mode::Note) if !talk.trim().is_empty() && talk.trim().chars().count() <= TALK_MAX => {
      Some(talk.trim().to_owned())
    }
    (Some(_), _) => {
      return Err(ApiError::bad_request("A talk is named over the whole note, in 1 to 100 characters."));
    }
  };
  let agency = Agency::of(&app)?;
  let asker = asker(&app, &agency, &headers, &reach.account).await?;
  let title = row.meta.title.clone();
  let whole = prompt(&id, &title, &ask);
  let key = talk
    .map(|talk| (reach.account.clone(), asker.supervisor.clone(), reach.owner.clone(), id.clone(), talk));
  let kept = key.as_ref().and_then(|key| app.talks.kept(key));
  let (words, continues) = match &kept {
    Some(talk) => (round_prompt(talk, &title, &ask), Some((talk.session.as_str(), whole.as_str()))),
    None => (whole.clone(), None),
  };
  let answered = agency.answer(&asker, &instructions(ask.mode), &words, continues, &id).await?;
  if answered.answer.as_deref().is_some_and(opens_fence_unclosed) {
    return Err(ApiError::unanswered(format!(
      "the agent's answer for note {id} ({title}) opens a code fence it never closes, so it cannot be read"
    )));
  }
  if let Some(key) = key {
    let read = answered.answer.as_deref().and_then(answered_lines).unwrap_or_else(|| ask.lines.clone());
    let talk = answered.session.map(|session| Talk {
      session,
      lines: read,
      title,
      used: Instant::now(),
    });
    app.talks.settle(key, talk);
  }
  Ok(Json(AgentAnswer {
    answer: answered.answer,
  }))
}

/// What a turn came back with: the agent's words, and the agent's own session it answered on.
struct Answered {
  answer: Option<String>,
  session: Option<String>,
}

/// Agency's control port, as the settings name it.
#[derive(Clone)]
pub struct Agency {
  /// The client of agency's address, on the road the base gives it: its socket beside its port where one
  /// answers on this machine, its address everywhere else.
  http: reqwest::Client,
  address: String,
  token: String,
  /// The note's own key, sent ahead of the token where the data root holds one.
  key: Option<String>,
  role: String,
}

impl Agency {
  /// The agency the settings name, its token read now; none named, the Agent answers nothing.
  pub fn of(app: &App) -> Answer<Self> {
    let settings = &app.settings.agent;
    let address = settings.address.trim().trim_end_matches('/').to_owned();
    if address.is_empty() {
      return Err(ApiError::no_agent("No agency is named, so no agent answers."));
    }
    let token = std::fs::read_to_string(app.settings.agent_token_path())
      .map(|token| token.trim().to_owned())
      .map_err(|_| ApiError::no_agent("Agency's token could not be read."))?;
    let http = bmo_app_transport::apply(reqwest::Client::builder().no_proxy(), &address)
      .build()
      .map_err(|why| ApiError::failed(why.to_string()))?;
    Ok(Self {
      http,
      address,
      token,
      key: declared::own_key(&app.settings).ok(),
      role: settings.role.clone(),
    })
  }

  /// One call of agency's control road: its answer read as JSON, whatever its status.
  pub async fn control(&self, method: reqwest::Method, path: &str) -> Result<Value, String> {
    self.send(method, path, None).await.map(|(_, answer)| answer)
  }

  /// One call made: its status and the body it answered with, whatever it answered.
  async fn send(
    &self,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
  ) -> Result<(reqwest::StatusCode, Value), String> {
    let request = |bearer: &str| {
      let request =
        self.http.request(method.clone(), format!("{}{path}", self.address)).bearer_auth(bearer);
      match body {
        Some(body) => request.json(body),
        None => request,
      }
    };
    let response = peers::under_key("agency", self.key.as_deref().map(&request), request(&self.token))
      .await
      .map_err(|why| format!("agency could not be reached: {why}"))?;
    let status = response.status();
    let answer = match response.json::<Value>().await {
      Ok(answer) => answer,
      Err(why) if status.is_success() => {
        return Err(format!("agency answered {status} {path} with a body that does not read: {why}"));
      }
      Err(_) => Value::Null,
    };
    Ok((status, answer))
  }

  /// Whose `name` is, as agency's own registration files it: an account's, an organisation unit's, or nobody's —
  /// which is how a name agency holds no row for reads too. Agency files a supervisor, so agency is the one asked:
  /// the service never judges a supervisor by the letters of its name.
  async fn owner_of(&self, name: &str) -> Result<Option<Owner>, String> {
    let get = reqwest::Method::GET;
    let path = format!("/supervisors/{name}");
    let (status, row) = self.send(get.clone(), &path, None).await?;
    if status == reqwest::StatusCode::NOT_FOUND {
      return Ok(None);
    }
    if !status.is_success() {
      return Err(refused(&get, &path, status, &row));
    }
    Ok(match (row["ownerAccount"].as_i64(), row["ownerUnit"].is_number()) {
      (Some(account), _) => Some(Owner::Account(account.to_string())),
      (None, true) => Some(Owner::Unit),
      (None, false) => None,
    })
  }

  /// The supervisor `account`'s asks stand under: the first by name of those agency has filed under it, or none.
  async fn supervisor_of_account(&self, account: &str) -> Result<Option<String>, String> {
    let get = reqwest::Method::GET;
    let path = format!("/supervisors?ownerAccount={account}");
    let (status, listed) = self.send(get.clone(), &path, None).await?;
    if !status.is_success() {
      return Err(refused(&get, &path, status, &listed));
    }
    let rows = listed["items"]
      .as_array()
      .ok_or_else(|| format!("agency's supervisors answer holds no list of items for account {account}"))?;
    Ok(
      rows
        .iter()
        .filter(|row| filed_under(row, account))
        .filter_map(|row| row["name"].as_str())
        .min()
        .map(str::to_owned),
    )
  }

  async fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let (status, answer) = self.send(method.clone(), path, body).await?;
    if status.is_success() {
      return Ok(answer);
    }
    Err(refused(&method, path, status, &answer))
  }

  /// The account's agent of the role: found where one stands under it, else added on the road and settings of the
  /// role's agent of no account, so a reader's asks run on a seat of their own account.
  async fn stand_agent(&self, account: &str) -> Result<(), String> {
    let listed = self
      .call(reqwest::Method::GET, &format!("/role-agents?role={}", self.role), None)
      .await?;
    let agents = listed["items"].as_array().ok_or_else(|| {
      format!("agency's role-agents answer holds no list of items for the role {}", self.role)
    })?;
    if agents.iter().any(|agent| filed_under(agent, account)) {
      return Ok(());
    }
    let shared = agents
      .iter()
      .find(|agent| agent["ownerAccount"].is_null() && agent["enabled"].as_bool() != Some(false))
      .ok_or_else(|| format!("the role {} holds no agent to copy for account {account}", self.role))?;
    let mut added = json!({
      "role": self.role,
      "name": format!("{}-u{account}", self.role),
      "ownerAccount": account,
      "enabled": true,
    });
    for field in [
      "provider",
      "model",
      "effort",
      "thinking",
      "answerTokens",
      "advisor",
      "sessions",
      "foldRatio",
    ] {
      if !shared[field].is_null() {
        added[field] = shared[field].clone();
      }
    }
    self.call(reqwest::Method::POST, "/role-agents", Some(&added)).await.map(|_| ())
  }

  /// One ask answered: a slot under the asker, a session on it with `instructions` and no tool — continuing the
  /// agent's session `continues` names, with the words that stand in for it where it cannot be resumed — one turn
  /// of `prompt`, and everything given back.
  async fn answer(
    &self,
    asker: &Asker,
    instructions: &str,
    prompt: &str,
    continues: Option<(&str, &str)>,
    note: &str,
  ) -> Answer<Answered> {
    if let Some(account) = &asker.account {
      self.stand_agent(account).await.map_err(ApiError::unanswered)?;
    }
    let owner = format!("{SOURCE}:{}", fresh_id());
    let held = Held {
      agency: self.clone(),
      owner: owner.clone(),
      given: false,
    };
    let answered = self.asked(asker, &owner, instructions, prompt, continues, note).await;
    held.give_back().await;
    answered
  }

  async fn asked(
    &self,
    asker: &Asker,
    owner: &str,
    instructions: &str,
    prompt: &str,
    continues: Option<(&str, &str)>,
    note: &str,
  ) -> Answer<Answered> {
    let asked = json!({
      "requestKey": owner,
      "owner": owner,
      "role": self.role,
      "source": SOURCE,
      "title": format!("note {note}"),
      "askedBy": asker.supervisor,
    });
    let slot = self
      .call(reqwest::Method::POST, "/slot-requests", Some(&asked))
      .await
      .map_err(ApiError::unanswered)?;
    let token = slot["token"]
      .as_str()
      .ok_or_else(|| ApiError::unanswered("agency named no slot"))?
      .to_owned();
    // A slot agency put under another account than the asker's own would run on another's seat: it is not used.
    if slot["account"].as_str() != asker.account.as_deref() {
      return Err(ApiError::unanswered(format!(
        "the slot asked under {} stands under another account",
        asker.supervisor
      )));
    }
    let mut state = state_of(&slot)?;
    while state != "active" {
      if state == "released" || state == "cancelled" {
        return Err(ApiError::unanswered(format!("the slot was given back while it waited: {state}")));
      }
      tokio::time::sleep(ADMISSION_PACE).await;
      let admitted = self
        .call(reqwest::Method::PATCH, &format!("/slot-requests/{token}"), Some(&json!({})))
        .await
        .map_err(ApiError::unanswered)?;
      state = state_of(&admitted)?;
    }
    let mut started = json!({
      "scope": "role",
      "slot": token,
      "line": LINE,
      "systemPrompt": instructions,
      "toolsAllowed": [],
    });
    let mut sent = json!({
      "prompt": prompt,
      "key": owner,
      "title": format!("note {note}"),
      "hearsWords": false,
    });
    match continues {
      Some((session, instead)) => {
        started["continues"] = json!(session);
        started["continuesElse"] = json!(instead);
      }
      None => sent["resume"] = json!({ "kind": "fresh" }),
    }
    let session = self
      .call(reqwest::Method::POST, "/sessions", Some(&started))
      .await
      .map_err(ApiError::unanswered)?;
    let session = session["id"].as_str().ok_or_else(|| ApiError::unanswered("agency named no session"))?;
    let turn = self
      .call(reqwest::Method::POST, &format!("/sessions/{session}/messages"), Some(&sent))
      .await
      .map_err(ApiError::unanswered)?;
    let harness = turn["reply"]["sessionId"].as_str().filter(|named| !named.is_empty()).map(str::to_owned);
    if let Some(answer) = turn["answer"].as_str().map(str::trim).filter(|answer| !answer.is_empty()) {
      return Ok(Answered {
        answer: Some(answer.to_owned()),
        session: harness,
      });
    }
    match turn["outcome"].as_str().filter(|outcome| *outcome != "answered") {
      Some(outcome) => Err(ApiError::unanswered(format!(
        "the agent's turn ended {outcome}: {}",
        turn["reason"].as_str().unwrap_or("no reason given")
      ))),
      None => Ok(Answered {
        answer: None,
        session: harness,
      }),
    }
  }
}

/// Whether agency's row is filed under `account`, which it answers as a number.
fn filed_under(row: &Value, account: &str) -> bool {
  match &row["ownerAccount"] {
    Value::Number(owner) => owner.to_string() == account,
    owner => owner.as_str() == Some(account),
  }
}

/// The state agency's slot answer names; an answer that names none is not one the service can act on.
fn state_of(slot: &Value) -> Answer<String> {
  slot["state"]
    .as_str()
    .map(str::to_owned)
    .ok_or_else(|| ApiError::unanswered("agency's slot answer names no state"))
}

/// Why a call to agency was no answer: the step and what it came back with.
fn refused(method: &reqwest::Method, path: &str, status: reqwest::StatusCode, answer: &Value) -> String {
  format!("{method} {path} answered {} {}", status.as_u16(), answer["code"].as_str().unwrap_or(""))
}

/// What an ask holds of agency, given back by its owner once the ask ends; an ask dropped before then, its caller
/// gone, gives it back from a task of its own.
struct Held {
  agency: Agency,
  owner: String,
  given: bool,
}

impl Held {
  async fn give_back(mut self) {
    self.given = true;
    release(&self.agency, &self.owner).await;
  }
}

impl Drop for Held {
  fn drop(&mut self) {
    if self.given {
      return;
    }
    let agency = self.agency.clone();
    let owner = std::mem::take(&mut self.owner);
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
      runtime.spawn(async move { release(&agency, &owner).await });
    }
  }
}

async fn release(agency: &Agency, owner: &str) {
  if let Err(why) = agency
    .call(reqwest::Method::DELETE, &format!("/slot-requests?owner={owner}"), None)
    .await
  {
    eprintln!("bmo-note: what {owner} held of agency was not given back: {why}");
  }
}
