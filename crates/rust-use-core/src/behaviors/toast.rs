use super::{action, dispatch, param};
use crate::{ActionError, ActionSpec, Args, Behavior, Describe, Page, Query, Value};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Severity of a toast message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastLevel {
    /// General information.
    Info,
    /// An operation succeeded.
    Success,
    /// A condition that may need attention.
    Warning,
    /// An operation failed or an error occurred.
    Error,
}

impl ToastLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// A toast notification and its optional expiration deadline.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToastMessage {
    /// Identifier used to dismiss this message.
    pub id: u64,
    /// Text shown to the user.
    pub text: String,
    /// Severity of the message.
    pub level: ToastLevel,
    /// Monotonic deadline, if any. Omitted from serialization.
    #[serde(skip)]
    pub expires: Option<Instant>,
}

/// A bounded queue of notifications that the app can expire from a timer.
///
/// While the queue has messages, agent snapshots show the newest message as
/// `="<level>: <text>"` and the count as `n=<count>`. Agents can use `dismiss(id:int)`
/// and `dismiss_all` while the queue is nonempty.
///
/// Agent queries return strings in the form `"<id> <level>: <text>"`, newest first.
/// The text filter matches a case-insensitive substring of the message text.
#[derive(Debug)]
pub struct Toast {
    messages: VecDeque<ToastMessage>,
    next_id: u64,
    max: usize,
}

impl Default for Toast {
    fn default() -> Self {
        Self {
            messages: VecDeque::new(),
            next_id: 1,
            max: 5,
        }
    }
}

impl Toast {
    /// Create an empty queue that retains up to five messages.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the maximum number of messages, dropping the oldest first.
    /// A limit of zero retains no messages.
    #[must_use]
    pub fn max(mut self, n: usize) -> Self {
        self.max = n;
        self.trim();
        self
    }

    /// Add a message and return its identifier.
    ///
    /// With no TTL or a TTL beyond the clock's range, the message has no expiration deadline.
    pub fn push(
        &mut self,
        text: impl Into<String>,
        level: ToastLevel,
        ttl: Option<Duration>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id = id.saturating_add(1);
        self.messages.push_back(ToastMessage {
            id,
            text: text.into(),
            level,
            expires: ttl.and_then(|ttl| Instant::now().checked_add(ttl)),
        });
        self.trim();
        id
    }

    /// Iterate over messages from oldest to newest.
    pub fn messages(&self) -> impl Iterator<Item = &ToastMessage> {
        self.messages.iter()
    }

    /// Remove a message by identifier.
    ///
    /// # Errors
    /// Returns a rejection if the identifier is absent.
    pub fn dismiss(&mut self, id: u64) -> Result<(), ActionError> {
        let Some(index) = self.messages.iter().position(|message| message.id == id) else {
            return Err(ActionError::Rejected(format!("no message {id}")));
        };
        self.messages.remove(index);
        Ok(())
    }

    /// Remove all messages.
    pub fn dismiss_all(&mut self) {
        self.messages.clear();
    }

    /// Remove messages whose deadlines are at or before `now`, returning the number removed.
    pub fn expire(&mut self, now: Instant) -> usize {
        let before = self.messages.len();
        self.messages
            .retain(|message| message.expires.is_none_or(|deadline| deadline > now));
        before - self.messages.len()
    }

    fn trim(&mut self) {
        let excess = self.messages.len().saturating_sub(self.max);
        self.messages.drain(..excess);
    }
}

const ACTIONS: [ActionSpec; 2] = [
    action("dismiss", "Dismiss a message.", &[param("id", "int")]),
    action("dismiss_all", "Dismiss all messages.", &[]),
];

impl Behavior for Toast {
    fn describe(&self, out: &mut Describe) {
        if let Some(message) = self.messages.back() {
            out.value(format!("{}: {}", message.level.as_str(), message.text))
                .attr("n", self.messages.len());
        }
    }

    fn actions(&self) -> Vec<ActionSpec> {
        ACTIONS.to_vec()
    }

    fn owns(&self, action: &str) -> bool {
        ACTIONS.iter().any(|a| a.name == action)
    }

    fn is_enabled(&self, name: &str) -> bool {
        !self.messages.is_empty() && self.owns(name)
    }

    fn invoke(&mut self, name: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        dispatch(&ACTIONS, name, args, || {
            if !self.is_enabled(name) {
                return Err(ActionError::Disabled(name.into()));
            }
            if name == "dismiss" {
                self.dismiss(args.get(0, "id")?)
            } else {
                self.dismiss_all();
                Ok(())
            }
        })
    }

    fn queryable(&self) -> bool {
        true
    }

    fn query(&self, q: &Query) -> Option<Page> {
        let needle = q.text.as_ref().map(|text| text.to_lowercase());
        let items = self.messages.iter().rev().filter(|message| {
            needle
                .as_ref()
                .is_none_or(|needle| message.text.to_lowercase().contains(needle))
        });
        Some(Page::from_iter(
            items.map(|message| {
                Value::String(format!(
                    "{} {}: {}",
                    message.id,
                    message.level.as_str(),
                    message.text,
                ))
            }),
            q,
        ))
    }
}
