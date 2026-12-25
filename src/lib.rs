//! The note service: editable notes kept as TipTap documents in the unit's own store, with their links
//! and comment threads, answered on its own port, with the console face that shows them
//! (`docs/design.md`, `docs/api.md`).

pub mod agent;
pub mod api;
pub mod app;
pub mod callers;
pub mod comments;
pub mod console;
pub mod declared;
pub mod doc;
pub mod error;
pub mod events;
pub mod folders;
pub mod links;
pub mod model;
pub mod own;
pub mod peers;
pub mod people;
pub mod relations;
pub mod removal;
pub mod search;
pub mod settings;
pub mod settle;
pub mod share;
pub mod store;
pub mod stream;
pub mod tool;
pub mod wire;

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;

use crate::api::router;
use crate::app::App;
use crate::settings::Settings;
use crate::store::Store;

/// The version this build answers with: the set's, which the testbed hands the build as `BMO_VERSION`, else
/// the manifest's placeholder (bmo-chat's `docs/conventions.md`, 「Versions」).
pub const VERSION: &str = match option_env!("BMO_VERSION") {
  Some(version) => version,
  None => env!("CARGO_PKG_VERSION"),
};

/// How long a declaration the account service did not take waits before it is made again.
const DECLARE_PAUSE: Duration = Duration::from_secs(5);

/// Opens the store and answers the routes on the settings' address until the process is told to stop,
/// the open event streams ended at once.
pub async fn serve(settings: Settings) -> Result<(), String> {
  let listener = TcpListener::bind(settings.server.listen)
    .await
    .map_err(|why| format!("{} could not be listened on: {why}", settings.server.listen))?;
  serve_on(settings, listener, bmo_app_service::shutdown_signal()).await
}

/// The service on a listener already bound, until `stop` resolves.
pub async fn serve_on(
  settings: Settings,
  listener: TcpListener,
  stop: impl Future<Output = ()> + Send + 'static,
) -> Result<(), String> {
  let store = Store::open(&settings.store_path())?;
  let app = App::new(settings, store);
  let face = if app.settings.console.token.is_empty() {
    eprintln!("bmo-note: the console face is not served: no console credential is set");
    None
  } else {
    match console::face(&app.settings.console.folder, &app) {
      Ok(face) => Some(face),
      Err(why) => {
        eprintln!("bmo-note: the console face is not served: {why}");
        None
      }
    }
  };
  let stopping = Arc::clone(&app);
  let writing = tokio::spawn(relations::keep_stream_owner(Arc::clone(&app)));
  let declaring = tokio::spawn(declared::keep_declared(Arc::new(app.settings.clone()), DECLARE_PAUSE));
  let running_work = bmo_app_service::manifest!()?.running_work;
  bmo_app_service::serve_as_until(listener, router(app, face), running_work, async move {
    stop.await;
    writing.abort();
    declaring.abort();
    stopping.events.stop();
  })
  .await
  .map_err(|why| why.to_string())
}
