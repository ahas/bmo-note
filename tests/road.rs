//! The road the note service's asks travel: agency's socket beside its port where one answers on this
//! machine, its address everywhere else (`docs/api.md`, 「Calls the note service makes」).
//!
//! Agency is the one unit this service calls, and its control port is the road every ask goes down, so the
//! road is checked from that client's side: a stand-in agency answers the listing of the role's agents with
//! the road it was reached by.

use axum::Router;
use axum::routing::get;
use bmo_note::agent::Agency;
use bmo_note::app::App;
use bmo_note::settings::Settings;
use bmo_note::store::Store;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use crate::support::Scratch;

/// The note service's state with agency named at `base`, its token held in a file of the scratch folder.
fn app_with_agency_at(scratch: &Scratch, base: &str) -> Arc<App> {
  // Agency's token is read from the data root's `env/` folder, where a relative file stands.
  std::fs::create_dir_all(scratch.join("env")).expect("the token folder is made");
  std::fs::write(scratch.join("env/agency.token"), "agency-token\n").expect("agency's token is written");
  let listen: SocketAddr = "127.0.0.1:0".parse().expect("an address to name the service by");
  // The settings folder holds nothing, so the defaults stand and every field below is named.
  let mut settings =
    Settings::read(&scratch.path, Some(std::collections::HashMap::new())).expect("the settings read");
  settings.server.listen = listen;
  settings.server.data_root = scratch.path.clone();
  settings.store.path = PathBuf::from("note.db");
  settings.agent.address = base.to_owned();
  settings.agent.token_file = PathBuf::from("agency.token");
  settings.agent.role = "note-assistant".to_owned();
  // An absolute store path, so no data root is consulted for a relative one.
  App::new(settings, Store::open(&scratch.join("note.db")).expect("the store opens"))
}

/// A stand-in agency, answering the read of the role's agents with the road it was reached by.
fn answered_on(road: &'static str) -> Router {
  let listed = json!({ "items": [{ "role": "note-assistant", "ownerAccount": road }] });
  Router::new().route("/role-agents", get(move || async move { axum::Json(listed.clone()) }))
}

/// The road the stand-in named, which its answer carries as the owner of the one agent it lists.
async fn road_an_ask_took(app: &App) -> String {
  let agency = Agency::of(app).expect("the settings name agency");
  let listed: Value = agency
    .control(reqwest::Method::GET, "/role-agents?role=note-assistant")
    .await
    .expect("the stand-in agency answered");
  listed["items"][0]["ownerAccount"]
    .as_str()
    .expect("the answer named its road")
    .to_owned()
}

#[tokio::test]
async fn a_call_to_a_unit_with_a_socket_beside_its_port_is_answered_on_that_socket() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  let sockets = bmo_app_transport::beside(&listener);
  let held = sockets.into_iter().next().expect("the socket beside the port");
  // The road is answered by the listener and the path kept by its standing: the test serves on the
  // one and clears the other once its own assertion has run.
  let (on_socket, standing) = held.into_parts();
  let over_address = tokio::spawn(async move { axum::serve(listener, answered_on("address")).await });
  let over_socket = tokio::spawn(async move { axum::serve(on_socket, answered_on("socket")).await });
  let scratch = Scratch::make("road-with-a-socket");
  let app = app_with_agency_at(&scratch, &base);

  let said = road_an_ask_took(&app).await;

  assert_eq!(said, "socket", "the ask reached agency by its socket");
  over_address.abort();
  over_socket.abort();
  drop(standing);
}

#[tokio::test]
async fn a_call_to_a_unit_with_no_socket_beside_its_port_is_answered_on_its_address() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  if let Some(standing) = bmo_app_transport::path_for(&base) {
    let _ = std::fs::remove_file(standing);
  }
  let over_address = tokio::spawn(async move { axum::serve(listener, answered_on("address")).await });
  let scratch = Scratch::make("road-without-a-socket");
  let app = app_with_agency_at(&scratch, &base);

  let said = road_an_ask_took(&app).await;

  assert_eq!(said, "address", "with no socket the address carries the ask");
  over_address.abort();
}
