//! The settings a start cannot do without (`docs/api.md`, 「Settings」): a start that finds no data root, or no
//! settings folder, stops and says which.

use std::process::Command;

use crate::support::Scratch;

/// The binary run with a clean environment, `settings` the settings folder it is handed and `home` the home
/// where one is.
fn health(settings: &Scratch, home: Option<&str>) -> (bool, String) {
  let mut command = Command::new(env!("CARGO_BIN_EXE_bmo-note"));
  command.arg("health").env_clear();
  command.env("BMO_NOTE_SETTINGS", &settings.path);
  if let Some(home) = home {
    command.env("HOME", home);
  }
  let output = command.output().expect("the binary runs");
  (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn a_start_with_no_data_root_and_no_home_stops_naming_the_data_root() {
  let scratch = Scratch::make("no-data-root");
  let (succeeded, said) = health(&scratch, None);
  assert!(!succeeded);
  assert!(
    said.contains("no data root") && said.contains("BMO_NOTE_SERVER__DATA_ROOT") && said.contains("HOME"),
    "{said}"
  );
}
