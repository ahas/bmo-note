//! What the tests share: the service started in this process on a loopback port over a scratch store
//! and a scratch console bundle, and calls of its routes.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::{post, put};
use bmo_note::settings::Settings;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// The service token.
pub const TOKEN: &str = "service-token";
/// The cap a test service holds, small enough to cross with one body.
pub const TEST_DOC_MAX: usize = 1024;
/// The image cap a test service holds, likewise.
pub const TEST_BLOB_MAX: usize = 4096;
/// The console's credential.
pub const CONSOLE: &str = "console-token";

/// The scratch folder a test runs in, removed when the test ends.
pub struct Scratch {
  pub path: PathBuf,
}

static SEQ: AtomicU64 = AtomicU64::new(0);

impl Scratch {
  /// A fresh scratch folder under the system's temporary one.
  pub fn make(name: &str) -> Self {
    let path = std::env::temp_dir().join(format!(
      "bmo-note-{}-{}-{name}",
      std::process::id(),
      SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).expect("the scratch folder is made");
    Self { path }
  }

  pub fn join(&self, tail: &str) -> PathBuf {
    self.path.join(tail)
  }

  /// The console bundle as bmo-ui's bundle build leaves it: a module, a stylesheet, words, the layer it was
  /// built on and the files the module loads, in a folder.
  pub fn bundle_folder(&self) -> PathBuf {
    let folder = self.join("dist");
    fs::create_dir_all(&folder).expect("the bundle folder is made");
    fs::write(folder.join("bundle.js"), "export default { routes: [] };\n").expect("the module is written");
    fs::write(folder.join("bundle.css"), ".note-screen{color:red}\n").expect("the stylesheet is written");
    fs::write(
      folder.join("words.json"),
      r#"{"en":{"note":{"title":"Notes"}},"ko":{"note":{"title":"Notes (ko)"}}}"#,
    )
    .expect("the words are written");
    fs::create_dir_all(folder.join("fonts")).expect("the font folder is made");
    fs::write(folder.join("editor-chunk.js"), "export const chunk = 1;\n").expect("the chunk is written");
    fs::write(folder.join("fonts/note.woff2"), "fontbytes").expect("the font is written");
    fs::write(folder.join("layer.json"), serde_json::json!({ "layer": release_layer() }).to_string())
      .expect("the layer is written");
    folder
  }
}

impl Drop for Scratch {
  fn drop(&mut self) {
    let _ = fs::remove_dir_all(&self.path);
  }
}

/// The service as it runs in the test process.
pub struct Ran {
  pub address: String,
  stop: Option<oneshot::Sender<()>>,
  task: Option<tokio::task::JoinHandle<()>>,
  accounts: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Ran {
  fn drop(&mut self) {
    if let Some(stop) = self.stop.take() {
      let _ = stop.send(());
    }
    if let Some(task) = self.task.take() {
      task.abort();
    }
    if let Some(accounts) = self.accounts.take() {
      accounts.abort();
    }
  }
}

impl Ran {
  /// Starts the service over `settings` on the `listener` the test holds open for it, answering at the
  /// settings' listen address until the `Ran` is dropped. The port is held, not probed: a test that let
  /// go of a port it only borrowed can be refused it at the real bind by another test's service.
  pub async fn start(settings: Settings, listener: TcpListener) -> Self {
    let address = settings.base_address();
    let (stop, ended) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
      let _ = bmo_note::serve_on(settings, listener, async move {
        let _ = ended.await;
      })
      .await;
    });
    Self {
      address,
      stop: Some(stop),
      task: Some(task),
      accounts: None,
    }
  }

  /// As `start`, over an account service that names every person and holds every relation asked of it, so a
  /// console reader's own read of the event stream stands.
  pub async fn start_naming_everyone(mut settings: Settings, listener: TcpListener) -> Self {
    let (accounts, address) = held_port().await;
    let app = Router::new()
      .route("/relations/check", post(|| async { Json(json!({ "allowed": true })) }))
      .route(
        "/relations",
        put(|| async { StatusCode::NO_CONTENT }).delete(|| async { StatusCode::NO_CONTENT }),
      );
    let task = tokio::spawn(async move {
      let _ = axum::serve(accounts, app).await;
    });
    settings.accounts.address = format!("http://{address}");
    settings.accounts.token = "accounts-token".to_owned();
    let mut ran = Self::start(settings, listener).await;
    ran.accounts = Some(task);
    ran
  }

  /// A call's builder: the method, the path, and the credential and reader headers the route reads.
  pub fn call(&self, method: &str, path: &str) -> reqwest::RequestBuilder {
    let client = reqwest::Client::builder().no_proxy().build().expect("an HTTP client");
    client
      .request(method.parse().expect("the method reads"), format!("{}{path}", self.address))
      .bearer_auth(TOKEN)
  }

  /// A call the console makes for a reader.
  pub fn as_reader(&self, method: &str, path: &str, key: &str, role: &str) -> reqwest::RequestBuilder {
    let client = reqwest::Client::builder().no_proxy().build().expect("an HTTP client");
    client
      .request(method.parse().expect("the method reads"), format!("{}{path}", self.address))
      .bearer_auth(CONSOLE)
      .header("Owner-Key", key)
      .header("Owner-Role", role)
  }

  /// A call the console makes for itself: the credential with no reader.
  pub fn as_console(&self, method: &str, path: &str) -> reqwest::RequestBuilder {
    let client = reqwest::Client::builder().no_proxy().build().expect("an HTTP client");
    client
      .request(method.parse().expect("the method reads"), format!("{}{path}", self.address))
      .bearer_auth(CONSOLE)
  }
}

/// A note made as the client would make one: its id, and its document under `title`.
pub fn note_body(id: &str, title: &str, doc: &Value) -> Value {
  serde_json::json!({
    "id": id,
    "doc": bmo_note::doc::titled(doc, title),
  })
}

/// A document as the editor writes one: an empty title node and one paragraph of words that tell it from
/// the documents of other marks.
pub fn sample_doc(mark: u8) -> Value {
  doc_of("", &[&format!("Words of the sample {mark}")])
}

/// A document of `title` and one paragraph a line.
pub fn doc_of(title: &str, lines: &[&str]) -> Value {
  let paragraphs = lines.iter().map(|line| {
    if line.is_empty() {
      serde_json::json!({ "type": "paragraph" })
    } else {
      serde_json::json!({ "type": "paragraph", "content": [{ "type": "text", "text": line }] })
    }
  });
  let title_node = if title.is_empty() {
    serde_json::json!({ "type": "title" })
  } else {
    serde_json::json!({ "type": "title", "content": [{ "type": "text", "text": title }] })
  };
  serde_json::json!({ "type": "doc", "content": std::iter::once(title_node).chain(paragraphs).collect::<Vec<_>>() })
}

/// A document's blocks, its title node set aside: what a test compares a read document by.
pub fn body_of(doc: &Value) -> Vec<Value> {
  doc["content"]
    .as_array()
    .expect("a document holds its nodes")
    .iter()
    .filter(|node| node["type"] != "title")
    .cloned()
    .collect()
}

/// The bytes a document is stored in.
pub fn size_of(doc: &Value) -> i64 {
  serde_json::to_vec(doc).expect("a document writes").len() as i64
}

/// A port held for a test service: the open listener and the address it answers at. A test hands the
/// listener to `Ran::start` without letting go of it, so no other test can be given the same port
/// between the probe and the bind.
pub async fn held_port() -> (TcpListener, SocketAddr) {
  let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port is free");
  let address = listener.local_addr().expect("the listener names its address");
  (listener, address)
}

/// A service over the default test settings, in a scratch folder of its own.
pub async fn running(name: &str) -> (Scratch, Ran) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let ran = Ran::start(settings(&scratch, listen), listener).await;
  (scratch, ran)
}

/// As `running`, over an account service that names every person and holds every relation asked of it.
pub async fn running_naming_everyone(name: &str) -> (Scratch, Ran) {
  let scratch = Scratch::make(name);
  let (listener, listen) = held_port().await;
  let ran = Ran::start_naming_everyone(settings(&scratch, listen), listener).await;
  (scratch, ran)
}

/// A note made by `owner` over the console under `title`, answering what the service says of it.
pub async fn made(ran: &Ran, owner: &str, id: &str, title: &str) -> Value {
  let (status, meta) = answered(ran.as_reader("POST", "/notes", owner, "member").json(&note_body(
    id,
    title,
    &sample_doc(1),
  )))
  .await;
  assert_eq!(status, StatusCode::CREATED, "{meta}");
  meta
}

/// The status alone of a call.
pub async fn status_of(request: reqwest::RequestBuilder) -> StatusCode {
  request.send().await.expect("the service answered").status()
}

/// The status and the JSON answer of a call, the JSON read where the answer carries any.
pub async fn answered(request: reqwest::RequestBuilder) -> (StatusCode, Value) {
  let response = request.send().await.expect("the service answered");
  let status = response.status();
  let value = response.json::<Value>().await.unwrap_or(Value::Null);
  (status, value)
}

/// The settings of a test service: the repository's defaults with its port, tokens, store and bundle
// folder replaced, read the way a deployment reads them.
pub fn settings(scratch: &Scratch, listen: SocketAddr) -> Settings {
  let folder = scratch.join("conf");
  fs::create_dir_all(&folder).expect("the settings folder is made");
  let toml = format!(
    "[server]\nlisten = \"{listen}\"\ntoken = \"{TOKEN}\"\n\
     data_root = \"{}\"\n\
     [console]\ntoken = \"{CONSOLE}\"\nfolder = \"{}\"\n\
     [store]\npath = \"{}\"\n\
     [notes]\nmax_doc_bytes = {}\nmax_blob_bytes = {}\n",
    scratch.join("data").display(),
    scratch.bundle_folder().display(),
    scratch.join("note.db").display(),
    TEST_DOC_MAX,
    TEST_BLOB_MAX
  );
  fs::write(folder.join("settings.local.toml"), toml).expect("the settings are written");
  Settings::read(&folder, Some(std::collections::HashMap::new())).expect("the settings read")
}

/// The client's folder.
const CLIENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/client");

/// The bmo-ui release file the client vendors, as its package manifest names it.
pub fn vendored_release() -> PathBuf {
  let manifest: Value = serde_json::from_slice(
    &fs::read(Path::new(CLIENT).join("package.json")).expect("the client's manifest reads"),
  )
  .expect("the client's manifest is JSON");
  let taken = manifest["devDependencies"]["bmo-ui"].as_str().expect("the client takes bmo-ui");
  Path::new(CLIENT).join(taken.strip_prefix("file:").expect("bmo-ui is taken as a file"))
}

/// The layer the vendored release names, as its own layer file in the packed file holds it: the layer a
/// bundle built on it names.
pub fn release_layer() -> &'static str {
  static LAYER: OnceLock<String> = OnceLock::new();
  LAYER.get_or_init(|| {
    let read = Command::new("tar")
      .arg("-xzOf")
      .arg(vendored_release())
      .arg("package/shared/layer.json")
      .output()
      .expect("tar runs");
    assert!(read.status.success(), "{}", String::from_utf8_lossy(&read.stderr));
    let file: Value = serde_json::from_slice(&read.stdout).expect("the release's layer file is JSON");
    file["layer"].as_str().expect("the release names its layer").to_owned()
  })
}
