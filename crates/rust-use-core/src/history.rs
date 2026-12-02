use std::{
    any::Any,
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{ComponentId, Ui, ui::lock};

pub(crate) type Snapshot = Box<dyn Any + Send>;

/// Records agent acts so they can be undone. Clones share the same history.
#[derive(Clone)]
pub struct History(Arc<Mutex<Entries>>);

struct Entries {
    capacity: usize,
    acts: VecDeque<RecordedAct>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// Keep the last 100 recorded acts.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Entries {
            capacity: 100,
            acts: VecDeque::new(),
        })))
    }

    /// Set the shared capacity and immediately discard any excess oldest acts.
    #[must_use]
    pub fn capacity(self, acts: usize) -> Self {
        let mut entries = lock(&self.0);
        entries.capacity = acts;
        let evicted = entries.evict();
        drop(entries);
        drop(evicted);
        self
    }

    /// Return the number of retained acts.
    pub fn len(&self) -> usize {
        lock(&self.0).acts.len()
    }

    /// Check whether this history has any retained acts.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Undo the latest act recorded for `ui`, restoring its components newest change first.
    /// Each restored component publishes one agent-originated restoration event.
    ///
    /// # Errors
    /// Returns a reason if the act cannot be undone in full.
    pub fn undo_agent(&self, ui: &Ui) -> Result<UndoReport, UndoError> {
        ui.undo_history(self)
    }

    pub(crate) fn push(&self, session: u64, components: BTreeMap<ComponentId, RecordedComponent>) {
        static NEXT_ACT: AtomicU64 = AtomicU64::new(1);
        if components.is_empty() {
            return;
        }
        let mut entries = lock(&self.0);
        entries.acts.push_back(RecordedAct {
            id: NEXT_ACT.fetch_add(1, Ordering::Relaxed),
            session,
            components,
        });
        let evicted = entries.evict();
        drop(entries);
        drop(evicted);
    }

    pub(crate) fn latest(&self, session: u64) -> Result<(u64, Vec<UndoTarget>), UndoError> {
        let entries = lock(&self.0);
        let act = entries
            .acts
            .iter()
            .rfind(|act| act.session == session)
            .ok_or(UndoError::Empty)?;
        let mut targets = Vec::with_capacity(act.components.len());
        for (&component, change) in &act.components {
            if change.saved.is_none() {
                return Err(UndoError::NotUndoable { component });
            }
            if change.conflicted {
                return Err(UndoError::Conflict { component });
            }
            targets.push(UndoTarget {
                component,
                revision: change.after,
                last_change: change.last_change,
            });
        }
        targets.sort_unstable_by_key(|target| std::cmp::Reverse(target.last_change));
        Ok((act.id, targets))
    }

    pub(crate) fn take(&self, session: u64, id: u64) -> Option<RecordedAct> {
        let mut entries = lock(&self.0);
        let index = entries
            .acts
            .iter()
            .rposition(|act| act.session == session)?;
        if entries.acts[index].id != id {
            return None;
        }
        entries.acts.remove(index)
    }

    pub(crate) fn rebase(&self, session: u64, component: ComponentId, before: u64, restored: u64) {
        let mut entries = lock(&self.0);
        if let Some(change) = entries
            .acts
            .iter_mut()
            .rev()
            .filter(|act| act.session == session)
            .find_map(|act| act.components.get_mut(&component))
            && change.after == before
        {
            change.after = restored;
        }
    }
}

impl Entries {
    fn evict(&mut self) -> Vec<RecordedAct> {
        self.acts
            .drain(..self.acts.len().saturating_sub(self.capacity))
            .collect()
    }
}

pub(crate) struct ActRecord {
    history: History,
    pub(crate) components: BTreeMap<ComponentId, RecordedComponent>,
}

impl ActRecord {
    pub(crate) fn new(history: History) -> Self {
        Self {
            history,
            components: BTreeMap::new(),
        }
    }

    pub(crate) fn capture(
        &mut self,
        id: ComponentId,
        before: u64,
        revision: u64,
        checkpoint: impl FnOnce() -> Option<Snapshot>,
    ) {
        self.components
            .entry(id)
            .or_insert_with(|| RecordedComponent {
                saved: checkpoint(),
                before,
                after: revision,
                last_change: 0,
                conflicted: false,
            });
    }

    pub(crate) fn advance(&mut self, id: ComponentId, start: u64, before_event: u64, after: u64) {
        if let Some(change) = self.components.get_mut(&id) {
            change.conflicted |= change.after != start || start != before_event;
            change.after = after;
            change.last_change = after;
        }
    }

    pub(crate) fn finish(mut self, session: u64) {
        self.components.retain(|_, change| change.last_change != 0);
        self.history.push(session, self.components);
    }
}

pub(crate) struct RecordedAct {
    id: u64,
    session: u64,
    pub(crate) components: BTreeMap<ComponentId, RecordedComponent>,
}

pub(crate) struct RecordedComponent {
    pub(crate) saved: Option<Snapshot>,
    pub(crate) before: u64,
    pub(crate) after: u64,
    pub(crate) last_change: u64,
    // Restoring the first checkpoint would erase a change made between this act's steps.
    pub(crate) conflicted: bool,
}

pub(crate) struct UndoTarget {
    pub(crate) component: ComponentId,
    pub(crate) revision: u64,
    last_change: u64,
}

/// The act and components restored by an undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoReport {
    /// Recorded act identifier.
    pub act: u64,
    /// Restored components in restoration order.
    pub components: Vec<ComponentId>,
}

/// The reason an agent act could not be undone.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UndoError {
    /// There is no recorded act for this registry.
    #[error("nothing to undo")]
    Empty,
    /// A later change would be overwritten.
    #[error("{component} changed after the agent's act; undo would overwrite it")]
    Conflict {
        /// Component with a conflicting change.
        component: ComponentId,
    },
    /// A touched primitive did not provide a checkpoint.
    #[error("{component} can't be undone (add #[primitive(checkpoint)])")]
    NotUndoable {
        /// Component without a checkpoint.
        component: ComponentId,
    },
    /// A touched component is no longer mounted.
    #[error("{component} is gone")]
    Unmounted {
        /// Missing component.
        component: ComponentId,
    },
    /// A registry interceptor denied restoration.
    #[error("denied: {0}")]
    Denied(String),
}
