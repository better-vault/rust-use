use std::{
    any::Any,
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, VecDeque, hash_map::RandomState},
    fmt,
    hash::BuildHasher,
    marker::PhantomData,
    num::ParseIntError,
    str::FromStr,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::approvals::Registration;
use crate::history::{ActRecord, Snapshot, UndoTarget};
use crate::{
    ActionError, ActionRequest, ActionSpec, Approvals, Args, Behavior, ChangeSource, Decision,
    Describe, History, InvokeError, Page, Primitive, Query, ResolveError, UndoError, UndoReport,
    Value,
};

/// Stable numeric component identifier, displayed as `@1`, `@2`, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(u32);

impl ComponentId {
    /// Return the numeric identifier.
    pub fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ComponentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.0)
    }
}

impl FromStr for ComponentId {
    type Err = ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.strip_prefix('@').unwrap_or(s).parse().map(Self)
    }
}

/// Component address resolved within a single registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ref {
    /// Address a stable id.
    Id(ComponentId),
    /// Match an exact, case-insensitive, accent-folded, or whole-word label, then a kind.
    /// Use `Section > Label` to scope matching by exact, case-insensitive, or accent-folded section.
    Label(String),
}

impl From<ComponentId> for Ref {
    fn from(id: ComponentId) -> Self {
        Self::Id(id)
    }
}

impl From<String> for Ref {
    fn from(s: String) -> Self {
        if s.starts_with('@')
            && let Ok(id) = s.parse()
        {
            return Self::Id(id);
        }
        Self::Label(s)
    }
}

impl From<&str> for Ref {
    fn from(s: &str) -> Self {
        s.to_owned().into()
    }
}

/// Agent-visible snapshot of one component.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentInfo {
    /// Whether agents are denied access.
    pub hidden: bool,
    /// Stable id.
    pub id: ComponentId,
    /// Primitive kind.
    pub name: &'static str,
    /// Human label.
    pub label: Option<String>,
    /// Human section name.
    pub section: Option<String>,
    /// Global revision at the latest change to this component.
    pub revision: u64,
    /// Visible state.
    pub describe: Describe,
    /// Most recent action still awaiting approval.
    pub pending: Option<String>,
    /// Most recent agent action error, cleared by a successful action or update.
    pub error: Option<String>,
    /// Currently enabled actions, in declaration order.
    pub actions: Vec<ActionSpec>,
    /// Whether the component supports queries.
    pub queryable: bool,
}

/// Notification of a committed change.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeEvent {
    /// Affected component.
    pub id: ComponentId,
    /// Global revision assigned to this change.
    pub revision: u64,
    /// Change origin.
    pub source: ChangeSource,
    /// Operation performed.
    pub kind: ChangeKind,
}

/// Operation that advanced the registry revision.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeKind {
    /// A new primitive was mounted.
    Mounted,
    /// A primitive was removed.
    Unmounted,
    /// A named action succeeded or changed visible state before being rejected.
    Action(String),
    /// An action started or finished waiting for approval.
    Pending,
    /// An agent action failed without reporting a primitive state change.
    Error,
    /// An atomic batch or undo restored the primitive's checkpoint.
    Restored,
    /// App code directly updated the primitive.
    Updated,
    /// The label or section was set.
    Relabeled,
    /// Agent visibility changed.
    Visibility,
}

/// Components affected since a given revision.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangeSet {
    /// Current registry revision.
    pub revision: u64,
    /// Mounted components changed since the supplied revision.
    pub changed: Vec<ComponentId>,
    /// Removed components among the last 1024 unmounts, plus newly hidden components for agent changes.
    pub removed: Vec<ComponentId>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

trait Erased: Behavior {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn checkpoint(&self) -> Option<Snapshot>;
    fn restore(&mut self, saved: Snapshot);
}

impl<P: Primitive> Erased for P {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn checkpoint(&self) -> Option<Snapshot> {
        Primitive::checkpoint(self)
    }

    fn restore(&mut self, saved: Snapshot) {
        Primitive::restore(self, saved);
    }
}

struct CellState {
    primitive: Box<dyn Erased>,
    reserved: bool,
}

type Cell = Arc<Mutex<CellState>>;

struct Entry {
    hidden: bool,
    // Revision at which agents last lost access, or zero if never visible.
    hidden_since: u64,
    name: &'static str,
    label: Option<String>,
    section: Option<String>,
    revision: u64,
    // Each wait is keyed by the revision that announced its start.
    pending: Vec<(u64, String)>,
    last_error: Option<String>,
    cell: Cell,
}

impl Entry {
    fn accessible(&self, source: ChangeSource) -> bool {
        source != ChangeSource::Agent || !self.hidden
    }
}

#[derive(Default)]
struct Registry {
    entries: BTreeMap<ComponentId, Entry>,
    last_id: u32,
    revision: u64,
    removed: VecDeque<(ComponentId, u64, u64)>,
}

impl Registry {
    fn event(&mut self, id: ComponentId, kind: ChangeKind, source: ChangeSource) -> ChangeEvent {
        self.revision += 1;
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.revision = self.revision;
        }
        ChangeEvent {
            id,
            kind,
            source,
            revision: self.revision,
        }
    }

    fn resolve(&self, r: Ref, source: ChangeSource) -> Result<ComponentId, ResolveError> {
        let query = match r {
            Ref::Id(id) => {
                return self
                    .entries
                    .get(&id)
                    .is_some_and(|e| e.accessible(source))
                    .then_some(id)
                    .ok_or_else(|| missing(id));
            }
            Ref::Label(query) => query,
        };
        let (sections, label) = if let Some((section, label)) = query.split_once(" > ") {
            (Some(self.matching_sections(section, source)?), label)
        } else {
            (None, query.as_str())
        };
        let lowercase = label.to_lowercase();
        let folded = without_marks(&lowercase);
        let mut matches: [Vec<_>; 5] = Default::default();
        let [exact, insensitive, accent_folded, whole_word, kind] = &mut matches;
        for (&id, e) in &self.entries {
            if !e.accessible(source)
                || sections.as_ref().is_some_and(|sections| {
                    e.section.as_deref().is_none_or(|s| !sections.contains(s))
                })
            {
                continue;
            }
            if let Some(candidate) = e.label.as_deref() {
                let bucket = if candidate == label {
                    Some(&mut *exact)
                } else {
                    let lower = candidate.to_lowercase();
                    if lower == lowercase {
                        Some(&mut *insensitive)
                    } else {
                        let normalized = without_marks(&lower);
                        if normalized == folded {
                            Some(&mut *accent_folded)
                        } else if contains_whole_words(&normalized, &folded) {
                            Some(&mut *whole_word)
                        } else {
                            None
                        }
                    }
                };
                if let Some(bucket) = bucket {
                    bucket.push((id, e));
                    continue;
                }
            }
            if e.name == label {
                kind.push((id, e));
            }
        }
        for candidates in matches {
            match candidates.as_slice() {
                [] => (),
                [(id, _)] => return Ok(*id),
                _ => {
                    let (candidates, described) = candidates
                        .into_iter()
                        .map(|(id, entry)| {
                            let label = entry.label.as_deref().unwrap_or(entry.name);
                            let description = match &entry.section {
                                Some(section) => format!("{section} > {label} {id}"),
                                None => format!("{label} {id}"),
                            };
                            (id, description)
                        })
                        .unzip();
                    return Err(ResolveError::Ambiguous {
                        query,
                        candidates,
                        described,
                    });
                }
            }
        }
        Err(ResolveError::NotFound(query))
    }

    fn matching_sections(
        &self,
        section: &str,
        source: ChangeSource,
    ) -> Result<BTreeSet<&str>, ResolveError> {
        let available: BTreeSet<_> = self
            .entries
            .values()
            .filter(|entry| entry.accessible(source))
            .filter_map(|entry| entry.section.as_deref())
            .collect();
        if let Some(&exact) = available.get(section) {
            return Ok([exact].into());
        }
        let lowercase = section.to_lowercase();
        let insensitive: BTreeSet<_> = available
            .iter()
            .copied()
            .filter(|name| name.to_lowercase() == lowercase)
            .collect();
        if !insensitive.is_empty() {
            return Ok(insensitive);
        }
        let folded = without_marks(&lowercase);
        let normalized: BTreeSet<_> = available
            .iter()
            .copied()
            .filter(|name| without_marks(&name.to_lowercase()) == folded)
            .collect();
        if normalized.is_empty() {
            return Err(ResolveError::SectionNotFound {
                section: section.to_owned(),
                sections: available.into_iter().map(str::to_owned).collect(),
            });
        }
        Ok(normalized)
    }
}

fn without_marks(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfd().filter(|&c| !is_combining_mark(c)).collect())
    }
}

fn contains_whole_words(label: &str, query: &str) -> bool {
    let Some(first) = query.chars().next() else {
        return false;
    };
    label.match_indices(first).any(|(start, _)| {
        !label[..start].ends_with(char::is_alphanumeric)
            && label[start..]
                .strip_prefix(query)
                .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    })
}

fn missing(id: ComponentId) -> ResolveError {
    ResolveError::NotFound(id.to_string())
}

pub(crate) type Hooks<F> = Arc<Mutex<Vec<Arc<F>>>>;

type Interceptor = dyn Fn(&ActionRequest<'_>) -> Decision + Send + Sync;

type Subscriber = dyn Fn(&ChangeEvent) + Send + Sync;

struct Inner {
    session: u64,
    state: Mutex<Registry>,
    notified_revision: Mutex<u64>,
    changed: Condvar,
    approver: Mutex<Option<Arc<Registration>>>,
    history: Mutex<Option<Arc<History>>>,
    interceptors: Hooks<Interceptor>,
    subscribers: Hooks<Subscriber>,
}

impl Default for Inner {
    fn default() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let session = RandomState::new()
            .hash_one((
                SystemTime::now(),
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed),
            ))
            .max(1);
        Self {
            session,
            state: Mutex::default(),
            notified_revision: Mutex::default(),
            changed: Condvar::new(),
            approver: Mutex::default(),
            history: Mutex::default(),
            interceptors: Arc::default(),
            subscribers: Arc::default(),
        }
    }
}

/// Thread-safe registry shared by all its clones.
///
/// ```
/// use rust_use_core::{Ui, Behavior, Describe, Primitive};
/// struct Counter(u32);
/// impl Behavior for Counter { fn describe(&self, out: &mut Describe) { out.value(self.0); } }
/// impl Primitive for Counter { const NAME: &'static str = "counter"; }
/// let ui = Ui::new();
/// let counter = ui.mount(Counter(0)).label("Score");
/// assert_eq!(ui.resolve("Score")?, counter.id());
/// # Ok::<(), rust_use_core::ResolveError>(())
/// ```
#[derive(Clone, Default)]
pub struct Ui {
    inner: Arc<Inner>,
}

impl Ui {
    /// Create an empty registry at revision zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mount a primitive and return a typed handle.
    ///
    /// # Panics
    /// Panics if all 32-bit component ids have been allocated.
    ///
    /// ```
    /// use rust_use_core::{Ui, Behavior, Describe, Primitive};
    /// struct Counter(u32);
    /// impl Behavior for Counter { fn describe(&self, out: &mut Describe) { out.value(self.0); } }
    /// impl Primitive for Counter { const NAME: &'static str = "counter"; }
    /// let counter = Ui::new().mount(Counter(3));
    /// assert_eq!(counter.read(|c| c.0), Some(3));
    /// ```
    pub fn mount<P: Primitive>(&self, primitive: P) -> Handle<P> {
        let mut state = lock(&self.inner.state);
        assert!(state.last_id < u32::MAX, "component id space exhausted");
        state.last_id += 1;
        let id = ComponentId(state.last_id);
        state.entries.insert(
            id,
            Entry {
                name: P::NAME,
                hidden: P::HIDDEN,
                hidden_since: 0,
                label: None,
                section: None,
                revision: 0,
                pending: Vec::new(),
                last_error: None,
                cell: Arc::new(Mutex::new(CellState {
                    primitive: Box::new(primitive),
                    reserved: false,
                })),
            },
        );
        let event = state.event(id, ChangeKind::Mounted, ChangeSource::Program);
        drop(state);
        self.notify(&event);
        Handle {
            ui: self.clone(),
            id,
            marker: PhantomData,
        }
    }

    /// Return the nonzero session id assigned to this registry at creation.
    ///
    /// It identifies one `Ui` instance and is shared by its clones. It carries no user identity.
    pub fn session(&self) -> u64 {
        self.inner.session
    }

    /// Read the latest global revision.
    pub fn revision(&self) -> u64 {
        lock(&self.inner.state).revision
    }

    /// Return the current revision once it exceeds `after` or the timeout expires.
    pub fn wait_for_change(&self, after: u64, timeout: Duration) -> u64 {
        let revision = self.revision();
        if revision > after {
            return revision;
        }
        let notified = lock(&self.inner.notified_revision);
        drop(
            self.inner
                .changed
                .wait_timeout_while(notified, timeout, |revision| *revision <= after),
        );
        self.revision()
    }

    /// Describe mounted components in ascending id order.
    pub fn components(&self) -> Vec<ComponentInfo> {
        self.components_for(ChangeSource::Program)
    }

    /// Describe only components accessible to the given source, in id order.
    pub fn components_for(&self, source: ChangeSource) -> Vec<ComponentInfo> {
        let ids: Vec<_> = lock(&self.inner.state)
            .entries
            .iter()
            .filter(|(_, e)| e.accessible(source))
            .map(|(&id, _)| id)
            .collect();
        ids.into_iter()
            .filter_map(|id| self.component_for(id, source).ok())
            .collect()
    }

    fn target(&self, r: Ref, source: ChangeSource) -> Result<(ComponentId, Cell), ResolveError> {
        let state = lock(&self.inner.state);
        let id = state.resolve(r, source)?;
        Ok((id, state.entries[&id].cell.clone()))
    }

    /// Describe one mounted component and its enabled actions.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous targets.
    pub fn component(&self, r: impl Into<Ref>) -> Result<ComponentInfo, ResolveError> {
        self.component_for(r, ChangeSource::Program)
    }

    /// Describe an accessible component and its enabled actions.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous accessible targets.
    pub fn component_for(
        &self,
        r: impl Into<Ref>,
        source: ChangeSource,
    ) -> Result<ComponentInfo, ResolveError> {
        let (id, cell) = self.target(r.into(), source)?;
        let guard = lock(&cell);
        let state = lock(&self.inner.state);
        let e = state
            .entries
            .get(&id)
            .filter(|e| e.accessible(source))
            .ok_or_else(|| missing(id))?;
        let hidden = e.hidden;
        let (name, label, revision) = (e.name, e.label.clone(), e.revision);
        let section = e.section.clone();
        let pending = e.pending.last().map(|(_, action)| action.clone());
        let error = e.last_error.clone();
        drop(state);
        let mut describe = Describe::new();
        guard.primitive.describe(&mut describe);
        let actions = enabled(&*guard.primitive);
        Ok(ComponentInfo {
            hidden,
            id,
            name,
            label,
            section,
            revision,
            describe,
            pending,
            error,
            actions,
            queryable: guard.primitive.queryable(),
        })
    }

    /// Resolve a component id, label, or kind.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous targets.
    pub fn resolve(&self, r: impl Into<Ref>) -> Result<ComponentId, ResolveError> {
        self.resolve_for(r, ChangeSource::Program)
    }

    /// Resolve a reference among components accessible to this source.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous accessible targets.
    pub fn resolve_for(
        &self,
        r: impl Into<Ref>,
        source: ChangeSource,
    ) -> Result<ComponentId, ResolveError> {
        lock(&self.inner.state).resolve(r.into(), source)
    }

    /// Collect changed ids and retained removals after a revision.
    pub fn changes_since(&self, revision: u64) -> ChangeSet {
        self.collect_changes(revision, false)
    }

    /// Collect changes visible to agents, including removals caused by hiding components.
    pub fn agent_changes_since(&self, revision: u64) -> ChangeSet {
        self.collect_changes(revision, true)
    }

    fn collect_changes(&self, revision: u64, agent: bool) -> ChangeSet {
        let state = lock(&self.inner.state);
        let mut removed: Vec<_> = state
            .removed
            .iter()
            .filter(|(_, unmount, visible_end)| {
                if agent {
                    *visible_end > revision
                } else {
                    *unmount > revision
                }
            })
            .map(|(id, _, _)| *id)
            .collect();
        if agent {
            removed.extend(
                state
                    .entries
                    .iter()
                    .filter(|(_, e)| e.hidden && e.hidden_since > revision)
                    .map(|(&id, _)| id),
            );
        }
        ChangeSet {
            revision: state.revision,
            changed: state
                .entries
                .iter()
                .filter(|(_, e)| e.revision > revision && (!agent || !e.hidden))
                .map(|(&id, _)| id)
                .collect(),
            removed,
        }
    }

    /// Dispatch an enabled action after applying registered interceptors.
    ///
    /// # Errors
    /// Returns resolution, availability, veto, or behavior errors.
    ///
    /// ```
    /// use rust_use_core::*;
    /// struct Counter(u32);
    /// impl Behavior for Counter {
    ///     fn describe(&self, out: &mut Describe) { out.value(self.0); }
    ///     fn actions(&self) -> Vec<ActionSpec> {
    ///         vec![ActionSpec::new("increment", "Add one", &[])]
    ///     }
    ///     fn invoke(&mut self, action: &str, _: &Args) -> Option<Result<Value, ActionError>> {
    ///         (action == "increment").then(|| { self.0 += 1; Ok(self.0.into()) })
    ///     }
    /// }
    /// impl Primitive for Counter { const NAME: &'static str = "counter"; }
    /// let ui = Ui::new();
    /// ui.mount(Counter(0));
    /// assert_eq!(ui.invoke("counter", "increment", (), ChangeSource::Agent)?, Value::from(1));
    /// # Ok::<(), InvokeError>(())
    /// ```
    pub fn invoke(
        &self,
        r: impl Into<Ref>,
        action: &str,
        args: impl Into<Args>,
        source: ChangeSource,
    ) -> Result<Value, InvokeError> {
        if source == ChangeSource::Agent {
            return self.agent_act(|act| act.invoke(r, action, args));
        }
        self.invoke_with(
            r.into(),
            action,
            &args.into(),
            source,
            Dispatch::Direct(None),
        )
    }

    /// Group the bridge's invocations into a single history entry.
    #[doc(hidden)]
    pub fn agent_act<T>(&self, f: impl FnOnce(&mut Act<'_>) -> T) -> T {
        let mut act = Act {
            ui: self,
            record: self.history().map(ActRecord::new),
        };
        let result = f(&mut act);
        if let Some(record) = act.record {
            record.finish(self.session());
        }
        result
    }

    fn invoke_with(
        &self,
        r: Ref,
        action: &str,
        args: &Args,
        source: ChangeSource,
        mut dispatch: Dispatch<'_, '_>,
    ) -> Result<Value, InvokeError> {
        let (id, cell) = self.target(r, source)?;
        let guard = lock(&cell);
        if !dispatch.is_atomic() && guard.reserved {
            return Err(InvokeError::TransactionActive(id));
        }
        let state = lock(&self.inner.state);
        let entry = state
            .entries
            .get(&id)
            .filter(|e| e.accessible(source))
            .ok_or_else(|| missing(id))?;
        let (name, label) = (entry.name, entry.label.clone());
        drop(state);
        let (mut guard, mut spec) =
            self.check_action(guard, id, name, action, source, dispatch.record())?;
        let confirm = spec.and_then(|a| a.confirm);
        let hooks = lock(&self.inner.interceptors).clone();
        let mut approval = None;
        if !hooks.is_empty() || (source == ChangeSource::Agent && confirm.is_some()) {
            drop(guard);
            let request = ActionRequest {
                id,
                component: name,
                label: label.as_deref(),
                action,
                args,
                source,
                confirm,
            };
            authorize(&hooks, &request).map_err(InvokeError::Denied)?;
            if source == ChangeSource::Agent
                && let Some(text) = confirm
            {
                self.resolve_for(id, source)?;
                let approver = lock(&self.inner.approver)
                    .clone()
                    .ok_or_else(|| InvokeError::Denied(format!("needs a person: {text}")))?;
                let pending = self.begin_pending(&request)?;
                let decision = approver.wait(&request, text);
                approval = pending.finish();
                if let (Some(record), Some((before, after))) = (dispatch.record(), approval) {
                    record.advance(id, before, before, after);
                }
                decision.map_err(InvokeError::Denied)?;
            }
            guard = lock(&cell);
            self.resolve_for(id, source)?;
            if !dispatch.is_atomic() && guard.reserved {
                return Err(InvokeError::TransactionActive(id));
            }
            (guard, spec) =
                self.check_action(guard, id, name, action, source, dispatch.record())?;
            let updated = spec.and_then(|a| a.confirm);
            if source == ChangeSource::Agent
                && updated != confirm
                && let Some(text) = updated
            {
                return Err(InvokeError::Denied(format!("needs a person: {text}")));
            }
        }
        let start = dispatch.capture(self, id, &*guard.primitive, approval);
        let before = spec.filter(|a| a.describe_on_rejection).map(|_| {
            let mut describe = Describe::new();
            guard.primitive.describe(&mut describe);
            describe
        });
        let Some(result) = guard.primitive.invoke(action, args) else {
            return Err(unknown(&*guard.primitive, name, action));
        };
        let changed = matches!(&result, Err(ActionError::Rejected(_)))
            && before.is_some_and(|before| {
                let mut after = Describe::new();
                guard.primitive.describe(&mut after);
                before != after
            });
        let event = self.action_event(id, action, source, result.as_ref().err(), changed);
        if let (Some(record), Some(start), Some((before, event))) =
            (dispatch.record(), start, &event)
        {
            record.advance(id, start, *before, event.revision);
        }
        drop(guard);
        if let Some((_, event)) = event {
            self.notify(&event);
        }
        result.map_err(InvokeError::from)
    }

    fn begin_pending(&self, request: &ActionRequest<'_>) -> Result<PendingWait<'_>, ResolveError> {
        let ActionRequest {
            id, action, source, ..
        } = *request;
        let mut state = lock(&self.inner.state);
        let revision = state.revision + 1;
        let entry = state
            .entries
            .get_mut(&id)
            .filter(|e| e.accessible(source))
            .ok_or_else(|| missing(id))?;
        let before = entry.revision;
        entry.pending.push((revision, action.into()));
        let event = state.event(id, ChangeKind::Pending, source);
        drop(state);
        let pending = PendingWait {
            ui: self,
            id,
            revision: Some(revision),
            before,
            source,
        };
        self.notify(&event);
        Ok(pending)
    }

    fn check_action<'a>(
        &self,
        guard: MutexGuard<'a, CellState>,
        id: ComponentId,
        name: &str,
        action: &str,
        source: ChangeSource,
        record: Option<&mut ActRecord>,
    ) -> Result<(MutexGuard<'a, CellState>, Option<ActionSpec>), InvokeError> {
        let p = &*guard.primitive;
        if !p.owns(action) {
            return Err(unknown(p, name, action));
        }
        if !p.is_enabled(action) {
            let error = ActionError::Disabled(action.into());
            let event = self.action_event(id, action, source, Some(&error), false);
            if let Some((before, event)) = event {
                if let Some(record) = record {
                    record.advance(id, before, before, event.revision);
                }
                drop(guard);
                self.notify(&event);
            }
            return Err(error.into());
        }
        let spec = p.actions().into_iter().find(|a| a.name == action);
        Ok((guard, spec))
    }

    // Call with the component locked so the action's result and its revision stay in order.
    fn action_event(
        &self,
        id: ComponentId,
        action: &str,
        source: ChangeSource,
        error: Option<&ActionError>,
        changed: bool,
    ) -> Option<(u64, ChangeEvent)> {
        let kind = if error.is_none() || changed {
            ChangeKind::Action(action.into())
        } else if source == ChangeSource::Agent {
            ChangeKind::Error
        } else {
            return None;
        };
        let mut state = lock(&self.inner.state);
        let entry = state.entries.get_mut(&id)?;
        match error {
            None => entry.last_error = None,
            Some(error) if source == ChangeSource::Agent => {
                entry.last_error = Some(error.to_string());
            }
            Some(_) => (),
        }
        let before = entry.revision;
        Some((before, state.event(id, kind, source)))
    }

    /// Run a batch of checkpointed actions from the given source.
    ///
    /// Actions publish their usual change events as they run. If the closure returns
    /// an error, touched primitives are restored in reverse order of first invocation.
    /// Recorded action errors follow the usual rules for clearing them.
    /// Each restoration advances the revision and publishes one [`ChangeKind::Restored`]
    /// event after the state has been restored.
    ///
    /// Prepared primitives remain readable. Other invocations and direct value updates
    /// on them are rejected until the batch ends, including during approval waits.
    /// Registry operations such as relabeling, hiding, and unmounting still apply.
    ///
    /// # Errors
    /// Returns the error from the closure after restoring the touched primitives.
    pub fn transaction<T, E>(
        &self,
        source: ChangeSource,
        f: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let record = if source == ChangeSource::Agent {
            self.history().map(ActRecord::new)
        } else {
            None
        };
        self.transaction_with(source, record, f)
    }

    fn transaction_with<T, E>(
        &self,
        source: ChangeSource,
        record: Option<ActRecord>,
        f: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut tx = Tx {
            ui: self,
            source,
            checkpoints: BTreeMap::new(),
            touched: Vec::new(),
            record,
        };
        let result = f(&mut tx);
        let events = if result.is_err() {
            tx.restore()
        } else {
            if let Some(mut record) = tx.record.take() {
                for (id, change) in &mut record.components {
                    change.saved = tx.checkpoints.get_mut(id).and_then(|cp| cp.saved.take());
                }
                record.finish(self.session());
            }
            Vec::new()
        };
        drop(tx);
        for event in events {
            self.notify(&event);
        }
        result
    }

    /// Query a component's optional paginated list.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous targets.
    pub fn query(&self, r: impl Into<Ref>, query: &Query) -> Result<Option<Page>, ResolveError> {
        self.query_for(r, query, ChangeSource::Program)
    }

    /// Query an accessible component using source-aware resolution.
    ///
    /// # Errors
    /// Returns a resolution error for missing or ambiguous accessible targets.
    pub fn query_for(
        &self,
        r: impl Into<Ref>,
        query: &Query,
        source: ChangeSource,
    ) -> Result<Option<Page>, ResolveError> {
        let (id, cell) = self.target(r.into(), source)?;
        let guard = lock(&cell);
        self.resolve_for(id, source)?;
        Ok(guard.primitive.query(query))
    }

    /// Install a queue for agent actions requiring a person. Replacing or dropping
    /// this registration releases its pending requests. See [`Approvals`].
    pub fn require_approval(&self, approvals: &Approvals) -> Subscription {
        let registration = Arc::new(Registration::new(approvals));
        let mut slot = lock(&self.inner.approver);
        if let Some(previous) = slot.replace(registration.clone()) {
            previous.close();
        }
        let inner = Arc::downgrade(&self.inner);
        Subscription {
            unregister: Some(Box::new(move || {
                if let Some(inner) = inner.upgrade() {
                    let mut slot = lock(&inner.approver);
                    if slot.as_ref().is_some_and(|r| Arc::ptr_eq(r, &registration)) {
                        slot.take();
                    }
                }
                registration.close();
            })),
        }
    }

    /// Install history for agent acts. Replacing or dropping the registration stops
    /// recording to that history. Acts already in progress retain their registration.
    pub fn record_history(&self, history: &History) -> Subscription {
        let registration = Arc::new(history.clone());
        let previous = lock(&self.inner.history).replace(registration.clone());
        drop(previous);
        let identity = Arc::downgrade(&registration);
        let inner = Arc::downgrade(&self.inner);
        Subscription {
            unregister: Some(Box::new(move || {
                if let Some(inner) = inner.upgrade() {
                    let mut slot = lock(&inner.history);
                    if slot
                        .as_ref()
                        .is_some_and(|r| identity.as_ptr() == Arc::as_ptr(r))
                    {
                        let removed = slot.take();
                        drop(slot);
                        drop(removed);
                    }
                }
            })),
        }
    }

    /// Return the installed history, if recording is enabled.
    pub fn history(&self) -> Option<History> {
        lock(&self.inner.history).as_deref().cloned()
    }

    pub(crate) fn undo_history(&self, history: &History) -> Result<UndoReport, UndoError> {
        let session = self.session();
        let (act, targets) = history.latest(session)?;
        let hooks = lock(&self.inner.interceptors).clone();
        let args = Args::default();
        let mut cells = Vec::with_capacity(targets.len());
        // Check permissions before reserving components. Hooks can read or update the UI.
        for target in &targets {
            let (cell, component, label) = {
                let state = lock(&self.inner.state);
                let entry = target.validate(&state)?;
                (entry.cell.clone(), entry.name, entry.label.clone())
            };
            let request = ActionRequest {
                id: target.component,
                component,
                label: label.as_deref(),
                action: "undo",
                args: &args,
                source: ChangeSource::Agent,
                confirm: None,
            };
            authorize(&hooks, &request).map_err(UndoError::Denied)?;
            cells.push(cell);
        }
        let reservations = targets
            .iter()
            .zip(cells)
            .map(|(target, cell)| {
                Reservation::acquire(cell).ok_or(UndoError::Conflict {
                    component: target.component,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut entry = {
            let state = lock(&self.inner.state);
            for target in &targets {
                target.validate(&state)?;
            }
            history.take(session, act).ok_or(UndoError::Empty)?
        };
        let mut events = Vec::with_capacity(targets.len());
        for (target, reservation) in targets.iter().zip(&reservations) {
            let component = target.component;
            let change = entry.components.get_mut(&component);
            if let Some(change) = change
                && let Some(saved) = change.saved.take()
            {
                let (before, event) =
                    self.restore_checkpoint(component, reservation, saved, ChangeSource::Agent);
                // Advance the predecessor only across a verified, uninterrupted sequence.
                if before == Some(target.revision) {
                    history.rebase(session, component, change.before, event.revision);
                }
                events.push(event);
            }
        }
        drop(reservations);
        let components = events.iter().map(|event| event.id).collect();
        for event in events {
            self.notify(&event);
        }
        Ok(UndoReport { act, components })
    }

    fn restore_checkpoint(
        &self,
        id: ComponentId,
        reservation: &Reservation,
        saved: Snapshot,
        source: ChangeSource,
    ) -> (Option<u64>, ChangeEvent) {
        let mut guard = lock(&reservation.0);
        guard.primitive.restore(saved);
        let mut state = lock(&self.inner.state);
        let before = state.entries.get(&id).map(|entry| entry.revision);
        (before, state.event(id, ChangeKind::Restored, source))
    }

    /// Register a veto hook for every source, in registration order.
    pub fn intercept(
        &self,
        f: impl Fn(&ActionRequest<'_>) -> Decision + Send + Sync + 'static,
    ) -> Subscription {
        register(&self.inner.interceptors, Arc::new(f))
    }

    /// Subscribe to committed changes.
    pub fn subscribe(&self, f: impl Fn(&ChangeEvent) + Send + Sync + 'static) -> Subscription {
        register(&self.inner.subscribers, Arc::new(f))
    }

    fn notify(&self, event: &ChangeEvent) {
        let mut revision = lock(&self.inner.notified_revision);
        // Concurrent changes can publish their events out of revision order.
        *revision = (*revision).max(event.revision);
        drop(revision);
        self.inner.changed.notify_all();

        let hooks = lock(&self.inner.subscribers).clone();
        for hook in hooks {
            hook(event);
        }
    }
}

impl UndoTarget {
    fn validate<'a>(&self, state: &'a Registry) -> Result<&'a Entry, UndoError> {
        let component = self.component;
        let entry = state
            .entries
            .get(&component)
            .ok_or(UndoError::Unmounted { component })?;
        if entry.revision > self.revision {
            return Err(UndoError::Conflict { component });
        }
        Ok(entry)
    }
}

struct PendingWait<'a> {
    ui: &'a Ui,
    id: ComponentId,
    revision: Option<u64>,
    before: u64,
    source: ChangeSource,
}

impl PendingWait<'_> {
    fn finish(mut self) -> Option<(u64, u64)> {
        self.complete()
    }

    fn complete(&mut self) -> Option<(u64, u64)> {
        let revision = self.revision.take()?;
        let mut state = lock(&self.ui.inner.state);
        let entry = state.entries.get_mut(&self.id)?;
        let contiguous = entry.revision == revision;
        entry.pending.retain(|(started, _)| *started != revision);
        let event = state.event(self.id, ChangeKind::Pending, self.source);
        drop(state);
        self.ui.notify(&event);
        contiguous.then_some((self.before, event.revision))
    }
}

impl Drop for PendingWait<'_> {
    fn drop(&mut self) {
        self.complete();
    }
}

struct Reservation(Cell);

impl Reservation {
    fn acquire(cell: Cell) -> Option<Self> {
        let mut guard = lock(&cell);
        if guard.reserved {
            return None;
        }
        guard.reserved = true;
        drop(guard);
        Some(Self(cell))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        lock(&self.0).reserved = false;
    }
}

struct Checkpoint {
    reservation: Reservation,
    saved: Option<Snapshot>,
    touched: bool,
}

enum Dispatch<'a, 'ui> {
    Direct(Option<&'a mut ActRecord>),
    Atomic(&'a mut Tx<'ui>),
}

impl Dispatch<'_, '_> {
    fn is_atomic(&self) -> bool {
        matches!(self, Self::Atomic(_))
    }

    fn capture(
        &mut self,
        ui: &Ui,
        id: ComponentId,
        primitive: &dyn Erased,
        approval: Option<(u64, u64)>,
    ) -> Option<u64> {
        let atomic = self.is_atomic();
        if let Self::Atomic(tx) = self {
            tx.touch(id);
        }
        let record = self.record()?;
        let revision = lock(&ui.inner.state).entries[&id].revision;
        // Skip this invocation's own approval notices when linking consecutive acts.
        let before = approval
            .filter(|&(_, after)| after == revision)
            .map_or(revision, |(before, _)| before);
        record.capture(id, before, revision, || {
            if atomic { None } else { primitive.checkpoint() }
        });
        Some(revision)
    }

    fn record(&mut self) -> Option<&mut ActRecord> {
        match self {
            Self::Direct(record) => record.as_deref_mut(),
            Self::Atomic(tx) => tx.record.as_mut(),
        }
    }
}

/// One bridge act, optionally recording checkpoints for history.
#[doc(hidden)]
pub struct Act<'a> {
    ui: &'a Ui,
    record: Option<ActRecord>,
}

impl Act<'_> {
    /// Invoke one step within this act.
    ///
    /// # Errors
    /// Returns the same errors as [`Ui::invoke`].
    pub fn invoke(
        &mut self,
        r: impl Into<Ref>,
        action: &str,
        args: impl Into<Args>,
    ) -> Result<Value, InvokeError> {
        self.ui.invoke_with(
            r.into(),
            action,
            &args.into(),
            ChangeSource::Agent,
            Dispatch::Direct(self.record.as_mut()),
        )
    }

    /// Execute this act as one atomic batch.
    ///
    /// # Errors
    /// Returns the closure's error if the batch is rolled back.
    pub fn transaction<T, E>(
        &mut self,
        f: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.ui
            .transaction_with(ChangeSource::Agent, self.record.take(), f)
    }
}

/// Action dispatch within a [`Ui::transaction`].
pub struct Tx<'a> {
    ui: &'a Ui,
    source: ChangeSource,
    checkpoints: BTreeMap<ComponentId, Checkpoint>,
    touched: Vec<ComponentId>,
    record: Option<ActRecord>,
}

impl Tx<'_> {
    /// Resolve a target and save its checkpoint if this batch has yet to prepare it.
    ///
    /// Call this for all targets before invoking any steps to validate the whole batch.
    /// Use the returned ids for dispatch to keep targets stable across relabeling.
    ///
    /// # Errors
    /// Returns an error if the target cannot be resolved, reserved, or checkpointed.
    pub fn prepare(&mut self, target: impl Into<Ref>) -> Result<ComponentId, InvokeError> {
        let (id, cell) = self.ui.target(target.into(), self.source)?;
        if self.checkpoints.contains_key(&id) {
            return Ok(id);
        }
        let mut guard = lock(&cell);
        let name = lock(&self.ui.inner.state)
            .entries
            .get(&id)
            .filter(|entry| entry.accessible(self.source))
            .ok_or_else(|| missing(id))?
            .name;
        if guard.reserved {
            return Err(InvokeError::TransactionActive(id));
        }
        let saved = guard
            .primitive
            .checkpoint()
            .ok_or(InvokeError::NotCheckpointable {
                id,
                component: name,
            })?;
        guard.reserved = true;
        drop(guard);
        self.checkpoints.insert(
            id,
            Checkpoint {
                reservation: Reservation(cell),
                saved: Some(saved),
                touched: false,
            },
        );
        Ok(id)
    }

    /// Prepare the target if needed and invoke an action with the registry's usual checks.
    ///
    /// # Errors
    /// Returns errors from preparation, action checks, approvals, or the action itself.
    pub fn invoke(
        &mut self,
        target: impl Into<Ref>,
        action: &str,
        args: impl Into<Args>,
    ) -> Result<Value, InvokeError> {
        let id = self.prepare(target)?;
        self.ui.invoke_with(
            id.into(),
            action,
            &args.into(),
            self.source,
            Dispatch::Atomic(self),
        )
    }

    fn touch(&mut self, id: ComponentId) {
        if let Some(checkpoint) = self.checkpoints.get_mut(&id)
            && !checkpoint.touched
        {
            checkpoint.touched = true;
            self.touched.push(id);
        }
    }

    fn restore(&mut self) -> Vec<ChangeEvent> {
        self.touched
            .iter()
            .rev()
            .filter_map(|id| {
                let checkpoint = self.checkpoints.get_mut(id)?;
                let (_, event) = self.ui.restore_checkpoint(
                    *id,
                    &checkpoint.reservation,
                    checkpoint.saved.take()?,
                    self.source,
                );
                Some(event)
            })
            .collect()
    }
}

fn authorize(hooks: &[Arc<Interceptor>], request: &ActionRequest<'_>) -> Result<(), String> {
    for hook in hooks {
        if let Decision::Deny(reason) = hook(request) {
            return Err(reason);
        }
    }
    Ok(())
}

fn enabled(p: &dyn Erased) -> Vec<ActionSpec> {
    p.actions()
        .into_iter()
        .filter(|a| p.is_enabled(a.name))
        .collect()
}

fn unknown(p: &dyn Erased, name: &str, action: &str) -> InvokeError {
    InvokeError::UnknownAction {
        component: name.into(),
        action: action.into(),
        available: enabled(p)
            .iter()
            .map(|a| a.name)
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// Typed access to a mounted primitive. Dropping a handle leaves it mounted.
pub struct Handle<P: Primitive> {
    ui: Ui,
    id: ComponentId,
    marker: PhantomData<fn() -> P>,
}

impl<P: Primitive> Clone for Handle<P> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            id: self.id,
            marker: PhantomData,
        }
    }
}

impl<P: Primitive> Handle<P> {
    /// Stable component id.
    pub fn id(&self) -> ComponentId {
        self.id
    }

    /// Registry owning the component.
    pub fn ui(&self) -> &Ui {
        &self.ui
    }

    /// Set the human label and return the handle.
    ///
    /// Not `#[must_use]`: `ui.mount(x).label("Mute");` without keeping the handle is a normal way
    /// to mount a component, since dropping a handle leaves the component mounted.
    #[allow(clippy::return_self_not_must_use)]
    pub fn label(self, label: impl Into<String>) -> Self {
        self.set_label(label);
        self
    }

    /// Set the human label and emit a relabel event if mounted.
    pub fn set_label(&self, label: impl Into<String>) {
        let label = label.into();
        let mut state = lock(&self.ui.inner.state);
        let Some(entry) = state.entries.get_mut(&self.id) else {
            return;
        };
        entry.label = Some(label);
        let event = state.event(self.id, ChangeKind::Relabeled, ChangeSource::Program);
        drop(state);
        self.ui.notify(&event);
    }

    /// Set the section name and return the handle.
    #[allow(clippy::return_self_not_must_use)]
    pub fn section(self, name: impl Into<String>) -> Self {
        self.set_section(Some(name.into()));
        self
    }

    /// Set or clear the section and emit a relabel event if it changed.
    pub fn set_section(&self, section: Option<String>) {
        let mut state = lock(&self.ui.inner.state);
        let Some(entry) = state.entries.get_mut(&self.id) else {
            return;
        };
        if entry.section == section {
            return;
        }
        entry.section = section;
        let event = state.event(self.id, ChangeKind::Relabeled, ChangeSource::Program);
        drop(state);
        self.ui.notify(&event);
    }

    /// Hide the component from agent discovery and dispatch.
    pub fn hide_from_agents(&self) {
        self.set_hidden(true);
    }

    /// Allow agents to discover and use this component.
    pub fn show_to_agents(&self) {
        self.set_hidden(false);
    }

    fn set_hidden(&self, hidden: bool) {
        let Ok((_, cell)) = self.ui.target(self.id.into(), ChangeSource::Program) else {
            return;
        };
        let guard = lock(&cell);
        let mut state = lock(&self.ui.inner.state);
        let next = state.revision + 1;
        let Some(entry) = state.entries.get_mut(&self.id) else {
            return;
        };
        if entry.hidden == hidden {
            return;
        }
        entry.hidden = hidden;
        if hidden {
            entry.hidden_since = next;
        }
        let event = state.event(self.id, ChangeKind::Visibility, ChangeSource::Program);
        drop(state);
        drop(guard);
        self.ui.notify(&event);
    }

    /// Read under the component lock, returning `None` after unmount.
    pub fn read<R>(&self, f: impl FnOnce(&P) -> R) -> Option<R> {
        let (_, cell) = self.ui.target(self.id.into(), ChangeSource::Program).ok()?;
        let guard = lock(&cell);
        self.ui.resolve(self.id).ok()?;
        Some(f(guard.primitive.as_any().downcast_ref()?))
    }

    /// Mutate directly under the component lock and report an update.
    /// Returns `None` if unmounted or reserved by an atomic batch.
    pub fn update<R>(&self, source: ChangeSource, f: impl FnOnce(&mut P) -> R) -> Option<R> {
        let (_, cell) = self.ui.target(self.id.into(), ChangeSource::Program).ok()?;
        let mut guard = lock(&cell);
        if guard.reserved {
            return None;
        }
        self.ui.resolve(self.id).ok()?;
        let result = f(guard.primitive.as_any_mut().downcast_mut()?);
        let mut state = lock(&self.ui.inner.state);
        state.entries.get_mut(&self.id)?.last_error = None;
        let event = state.event(self.id, ChangeKind::Updated, source);
        drop(state);
        drop(guard);
        self.ui.notify(&event);
        Some(result)
    }

    /// Dispatch a named action through the owning registry.
    ///
    /// # Errors
    /// Propagates errors from [`Ui::invoke`].
    pub fn invoke(
        &self,
        action: &str,
        args: impl Into<Args>,
        source: ChangeSource,
    ) -> Result<Value, InvokeError> {
        self.ui.invoke(self.id, action, args, source)
    }

    /// Remove the component, invalidating all its handles.
    pub fn unmount(self) {
        let Ok((_, cell)) = self.ui.target(self.id.into(), ChangeSource::Program) else {
            return;
        };
        let guard = lock(&cell);
        let mut state = lock(&self.ui.inner.state);
        let Some(entry) = state.entries.remove(&self.id) else {
            return;
        };
        let event = state.event(self.id, ChangeKind::Unmounted, ChangeSource::Program);
        if state.removed.len() == 1024 {
            state.removed.pop_front();
        }
        state.removed.push_back((
            self.id,
            event.revision,
            if entry.hidden {
                entry.hidden_since
            } else {
                event.revision
            },
        ));
        drop(state);
        drop(guard);
        self.ui.notify(&event);
    }

    /// Whether the component is still mounted.
    pub fn is_mounted(&self) -> bool {
        self.ui.resolve(self.id).is_ok()
    }
}

/// Registration guard that unregisters its callback when dropped.
#[must_use]
pub struct Subscription {
    unregister: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl Subscription {
    /// Leave the callback registered for the registry's lifetime.
    pub fn detach(mut self) {
        self.unregister = None;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(f) = self.unregister.take() {
            f();
        }
    }
}

pub(crate) fn register<F: ?Sized + Send + Sync + 'static>(
    hooks: &Hooks<F>,
    f: Arc<F>,
) -> Subscription {
    lock(hooks).push(f.clone());
    let hooks = Arc::downgrade(hooks);
    Subscription {
        unregister: Some(Box::new(move || {
            if let Some(hooks) = hooks.upgrade() {
                lock(&hooks).retain(|hook| !Arc::ptr_eq(hook, &f));
            }
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::Ui;

    #[test]
    fn session_identifies_the_registry() {
        let first = Ui::new();
        let second = Ui::new();
        assert_ne!(first.session(), 0);
        assert_ne!(second.session(), 0);
        assert_ne!(first.session(), second.session());
        assert_eq!(first.session(), first.clone().session());
    }
}
