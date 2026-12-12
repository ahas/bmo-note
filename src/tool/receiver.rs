//! The receiver, as the hosted tool asks it: the account a supervisor acts as, which is the account agency
//! registers as that supervisor's owner and never another's, and whether every word of the turn it is answering
//! is that person's own (the receiver's `docs/api.md`, 「Supervisors」). Nothing else in this repository reaches
//! the receiver.

use std::fmt;

use serde::Deserialize;
use serde_json::Value;

use crate::settings::Settings;
use crate::{declared, peers};

/// Why the receiver gave the tool no account to act as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiverError {
  /// The settings name no address or no token for it.
  Unconfigured(String),
  /// It refused the call: the supervisor, where it knows none of that name or agency registers that one under an
  /// organisation unit or under no owner account at all (`is_no_account`), or the tool's own call.
  Refused {
    status: u16,
    code: String,
    error: String,
  },
  /// Nothing answered at its address, or not in the shape its document states.
  Unreached(String),
}

/// The codes the receiver refuses a supervisor with when that supervisor has no account of its own to act as: it
/// knows no supervisor of that name, files it under an organisation unit, or registers it with no owner account.
const NO_ACCOUNT_CODES: [&str; 3] = ["unknown-supervisor", "units-supervisor", "no-owner-account"];

impl ReceiverError {
  /// Whether the receiver refused because the supervisor has no account of its own, rather than refusing the
  /// tool's own call or failing.
  pub fn is_no_account(&self) -> bool {
    matches!(self, Self::Refused { code, .. } if NO_ACCOUNT_CODES.contains(&code.as_str()))
  }
}

impl fmt::Display for ReceiverError {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Unconfigured(why) => write!(out, "{why}"),
      Self::Refused {
        status,
        code,
        error,
      } => write!(out, "the receiver answered {status} {code}: {error}"),
      Self::Unreached(why) => write!(out, "the receiver did not answer: {why}"),
    }
  }
}

/// What the receiver told of one supervisor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acting {
  /// The account's id written out, which is the account key the note service knows the person by.
  pub account: String,
  /// Whether every word of the turn the supervisor is answering is that person's own; `None` where the receiver
  /// answered no such thing, which stands for false: nothing is personal until it is said.
  pub personal_turn: Option<bool>,
}

/// The receiver's answer to `GET /acting-account`; only what this reads.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Told {
  account: Value,
  personal_turn: Option<bool>,
}

/// The receiver at the address the settings name, with its token.
pub struct Receiver {
  http: reqwest::Client,
  address: String,
  token: String,
  /// The tool host's key, sent ahead of the token where the data root holds one.
  key: Option<String>,
}

impl Receiver {
  /// The receiver the deployment's settings name, on the road its address gives. Refused where the settings
  /// leave its address or its token out, since then no call can reach a person.
  pub fn of(settings: &Settings) -> Result<Self, ReceiverError> {
    let address = settings.receiver.address.trim().trim_end_matches('/');
    let token = settings.receiver.token.trim();
    let unnamed =
      |what| ReceiverError::Unconfigured(format!("the settings name no {what} for the receiver"));
    if address.is_empty() {
      return Err(unnamed("address"));
    }
    if token.is_empty() {
      return Err(unnamed("token"));
    }
    let http = bmo_app_transport::apply(reqwest::Client::builder().no_proxy(), address)
      .build()
      .map_err(|why| ReceiverError::Unconfigured(why.to_string()))?;
    Ok(Self {
      http,
      address: address.to_owned(),
      token: token.to_owned(),
      key: declared::unit_key(settings, "agency").ok(),
    })
  }

  /// What `supervisor` acts as: its own owner account, never another's, beside the reading of the turn it is
  /// answering.
  pub async fn acting_for(&self, supervisor: &str) -> Result<Acting, ReceiverError> {
    let unreached = |why: String| ReceiverError::Unreached(why);
    let request = |bearer: &str| {
      self
        .http
        .get(format!("{}/acting-account", self.address))
        .bearer_auth(bearer)
        .query(&[("supervisor", supervisor)])
    };
    let answer = peers::under_key("the receiver", self.key.as_deref().map(&request), request(&self.token))
      .await
      .map_err(|why| unreached(why.to_string()))?;
    let status = answer.status();
    let read: Value = answer.json().await.map_err(|why| unreached(why.to_string()))?;
    if !status.is_success() {
      let named = |key: &str| read.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
      return Err(ReceiverError::Refused {
        status: status.as_u16(),
        code: named("code"),
        error: named("error"),
      });
    }
    let told: Told = serde_json::from_value(read).map_err(|why| unreached(why.to_string()))?;
    let account = match &told.account {
      Value::Number(number) => number.to_string(),
      Value::String(text) => text.trim().to_owned(),
      _ => String::new(),
    };
    if account.is_empty() {
      return Err(unreached(format!("no account was answered for supervisor {supervisor}")));
    }
    Ok(Acting {
      account,
      personal_turn: told.personal_turn,
    })
  }
}
