//! Public registry contract and callback reentrancy tests.
#![allow(clippy::unwrap_used)]

use rust_use_core::*;
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Default)]
struct Counter(Cell<u32>);
impl Behavior for Counter {
    fn describe(&self, out: &mut Describe) {
        out.value(self.0.get());
    }
    fn actions(&self) -> Vec<ActionSpec> {
        ["add", "reset", "fallthrough"]
            .map(|name| {
                ActionSpec::new(
                    name,
                    "",
                    if name == "add" {
                        const { &[ParamSpec::new("amount", "int")] }
                    } else {
                        &[]
                    },
                )
            })
            .to_vec()
    }
    fn is_enabled(&self, action: &str) -> bool {
        action != "reset" || self.0.get() > 0
    }
    fn invoke(&mut self, action: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        match action {
            "add" => Some(args.get::<u32>(0, "amount").map(|n| {
                self.0.set(self.0.get() + n);
                self.0.get().into()
            })),
            "reset" => {
                self.0.set(0);
                Some(Ok(Value::Null))
            }
            _ => None,
        }
    }
    fn queryable(&self) -> bool {
        true
    }
    fn query(&self, q: &Query) -> Option<Page> {
        Some(Page::from_iter((0..self.0.get()).map(Value::from), q))
    }
}
impl Primitive for Counter {
    const NAME: &'static str = "counter";
}

#[test]
fn lifecycle_and_revision_history() {
    let ui = Ui::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let log = events.clone();
    ui.subscribe(move |e| log.lock().unwrap().push(e.clone()))
        .detach();
    assert_eq!(ui.revision(), 0);
    let h = ui.mount(Counter::default());
    let id = h.id();
    assert_eq!(id.get(), 1);
    assert_eq!(ui.component(id).unwrap().revision, 1);
    let h = h.label("Score");
    assert_eq!(ui.component("Score").unwrap().revision, 2);
    assert_eq!(h.update(ChangeSource::User, |c| c.0.set(3)), Some(()));
    assert_eq!(ui.component(id).unwrap().revision, 3);
    assert_eq!(
        h.invoke("add", (2,), ChangeSource::Agent).unwrap(),
        Value::from(5)
    );
    let info = ui.component(id).unwrap();
    assert_eq!(info.revision, 4);
    assert_eq!(info.describe.primary(), Some(&5.into()));
    assert_eq!(info.actions[0].params[0].name, "amount");
    assert_eq!(ui.changes_since(1).changed, [id]);
    drop(h.clone());
    assert!(h.is_mounted());
    h.clone().unmount();
    assert!(!h.is_mounted());
    assert!(h.read(|_| ()).is_none());
    assert!(h.update(ChangeSource::User, |_| ()).is_none());
    h.set_label("gone");
    h.unmount();
    let other = ui.mount(Counter::default()).id();
    assert_eq!(other.get(), 2);
    assert_eq!(
        ui.changes_since(0),
        ChangeSet {
            revision: 6,
            changed: vec![other],
            removed: vec![id]
        }
    );
    assert!(ui.changes_since(5).removed.is_empty());
    assert_eq!(
        ui.components().iter().map(|i| i.id).collect::<Vec<_>>(),
        [other]
    );
    let events = events.lock().unwrap();
    let expected = [
        (ChangeKind::Mounted, ChangeSource::Program),
        (ChangeKind::Relabeled, ChangeSource::Program),
        (ChangeKind::Updated, ChangeSource::User),
        (ChangeKind::Action("add".into()), ChangeSource::Agent),
        (ChangeKind::Unmounted, ChangeSource::Program),
        (ChangeKind::Mounted, ChangeSource::Program),
    ];
    for (i, (kind, source)) in expected.into_iter().enumerate() {
        assert_eq!(
            events[i],
            ChangeEvent {
                id: if i == 5 { other } else { id },
                revision: i as u64 + 1,
                kind,
                source
            }
        );
    }
    assert_eq!(events.len(), 6);
}

#[test]
fn dispatch_errors_and_veto_order() {
    let ui = Ui::new();
    let h = ui.mount(Counter::default()).label("Score");
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let read = h.clone();
    let first = ui.intercept(move |r| {
        assert_eq!(
            (r.id, r.component, r.label, r.action, r.source),
            (
                read.id(),
                "counter",
                Some("Score"),
                "add",
                ChangeSource::Agent
            )
        );
        assert_eq!(r.args.as_slice(), &[Value::from(3)]);
        assert_eq!(read.read(|c| c.0.get()), Some(0));
        assert_eq!(read.ui().component(r.id).unwrap().revision, 3);
        count.fetch_add(1, Ordering::SeqCst);
        Decision::Deny("locked".into())
    });
    let second = ui.intercept(|_| panic!("called after denial"));
    let invoke = |a| h.invoke(a, (3,), ChangeSource::Agent);
    let unknown = |a: &str| InvokeError::UnknownAction {
        component: "counter".into(),
        action: a.into(),
        available: "add,fallthrough".into(),
    };
    assert!(matches!(
        ui.invoke("absent", "add", (), ChangeSource::Agent),
        Err(InvokeError::Resolve(_))
    ));
    assert_eq!(invoke("typo"), Err(unknown("typo")));
    assert_eq!(
        invoke("reset"),
        Err(ActionError::Disabled("reset".into()).into())
    );
    assert_eq!(
        ui.component(h.id()).unwrap().error,
        Some(ActionError::Disabled("reset".into()).to_string())
    );
    assert_eq!(invoke("add"), Err(InvokeError::Denied("locked".into())));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop((first, second));
    assert_eq!(invoke("fallthrough"), Err(unknown("fallthrough")));
    assert_eq!(
        h.invoke("add", (), ChangeSource::User),
        Err(ActionError::MissingArg("amount").into())
    );
    assert_eq!(ui.revision(), 3);
    assert_eq!(Decision::from(false), Decision::Deny("denied".into()));
    let guard = ui.intercept(|_| false.into());
    for source in [
        ChangeSource::Program,
        ChangeSource::User,
        ChangeSource::Agent,
    ] {
        assert_eq!(
            h.invoke("add", (1,), source),
            Err(InvokeError::Denied("denied".into()))
        );
    }
    drop(guard);
    assert_eq!(ui.revision(), 3);
}

struct TextField(TextInput);

impl Behavior for TextField {
    fn describe(&self, out: &mut Describe) {
        self.0.describe(out);
    }

    fn actions(&self) -> Vec<ActionSpec> {
        self.0.actions()
    }

    fn is_enabled(&self, action: &str) -> bool {
        self.0.is_enabled(action)
    }

    fn invoke(&mut self, action: &str, args: &Args) -> Option<Result<Value, ActionError>> {
        self.0.invoke(action, args)
    }
}

impl Primitive for TextField {
    const NAME: &'static str = "text-field";
}

#[test]
fn agent_error_clears_on_success_or_update() {
    let ui = Ui::new();
    let field = ui.mount(TextField(TextInput::new().max_len(3)));
    let info = || ui.component(field.id()).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let log = events.clone();
    let _subscriber = ui.subscribe(move |event| log.lock().unwrap().push(event.clone()));
    let set = |text, source| field.invoke("set", (text,), source);

    let rejected = ActionError::Rejected("too long: max 3 characters".into());
    assert_eq!(
        set("long", ChangeSource::Agent),
        Err(rejected.clone().into())
    );
    let failure = info();
    assert_eq!(failure.error, Some(rejected.to_string()));
    assert_eq!(failure.revision, 2);
    assert_eq!(
        *events.lock().unwrap(),
        [ChangeEvent {
            id: field.id(),
            revision: 2,
            source: ChangeSource::Agent,
            kind: ChangeKind::Error,
        }]
    );
    set("yes", ChangeSource::User).unwrap();
    assert_eq!(info().error, None);

    let veto = ui.intercept(|_| Decision::Deny("locked".into()));
    assert_eq!(
        set("no", ChangeSource::Agent),
        Err(InvokeError::Denied("locked".into()))
    );
    assert_eq!(info().error, None);
    assert_eq!(ui.revision(), 3);
    drop(veto);

    let error = field.invoke("set", (1,), ChangeSource::Agent).unwrap_err();
    assert!(matches!(
        error,
        InvokeError::Action(ActionError::InvalidArg { .. })
    ));
    assert_eq!(info().error, Some(error.to_string()));
    assert_eq!(field.update(ChangeSource::Program, |_| ()), Some(()));
    assert_eq!(info().error, None);
    assert_eq!(ui.revision(), 5);
}

#[test]
fn changed_rejection_records_error_in_the_action_revision() {
    let ui = Ui::new();
    let field = ui.mount(TextField(
        TextInput::new().validate(|_| Err("try again".into())),
    ));
    let before = ui.revision();
    let (tx, rx) = mpsc::channel();
    let read = ui.clone();
    let _subscriber = ui.subscribe(move |event| {
        tx.send((event.clone(), read.component(event.id).unwrap()))
            .unwrap();
    });
    assert_eq!(
        field.invoke("set", ("new",), ChangeSource::Agent),
        Err(ActionError::Rejected("try again".into()).into())
    );
    let (event, info) = rx.try_recv().unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(event.kind, ChangeKind::Action("set".into()));
    assert_eq!(event.revision, before + 1);
    assert_eq!(ui.revision(), event.revision);
    assert_eq!(info.revision, event.revision);
    assert_eq!(info.describe.primary(), Some(&Value::from("new")));
    assert_eq!(info.error.as_deref(), Some("try again"));
}

struct Confirming;

impl Behavior for Confirming {
    fn describe(&self, _: &mut Describe) {}

    fn actions(&self) -> Vec<ActionSpec> {
        ["first", "second"]
            .map(|name| ActionSpec::new(name, "", &[]).confirm("Continue?"))
            .to_vec()
    }

    fn invoke(&mut self, _: &str, _: &Args) -> Option<Result<Value, ActionError>> {
        Some(Ok(Value::Null))
    }
}

impl Primitive for Confirming {
    const NAME: &'static str = "confirming";
}

#[test]
fn pending_is_visible_until_approval_is_answered() {
    for approved in [true, false] {
        let ui = Ui::new();
        let target = ui.mount(Confirming);
        let id = target.id();
        let approvals = Approvals::new().timeout(Duration::from_secs(5));
        let _registration = ui.require_approval(&approvals);
        let (requests, next_request) = mpsc::channel();
        let _listener = approvals.on_request(move |request| requests.send(request.id).unwrap());
        let (events, next_event) = mpsc::channel();
        let _subscriber = ui.subscribe(move |event| events.send(event.clone()).unwrap());
        thread::scope(|scope| {
            let worker = scope.spawn(|| target.invoke("first", (), ChangeSource::Agent));
            let request = next_request.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(ui.component(id).unwrap().pending.as_deref(), Some("first"));
            assert_eq!(ui.agent_changes_since(1).changed, [id]);
            let result = if approved {
                assert!(approvals.approve(request));
                Ok(Value::Null)
            } else {
                assert!(approvals.deny(request, "no"));
                Err(InvokeError::Denied("no".into()))
            };
            assert_eq!(worker.join().unwrap(), result);
        });
        let info = ui.component(id).unwrap();
        assert_eq!(info.pending, None);
        assert_eq!(info.error, None);
        assert_eq!(ui.agent_changes_since(2).changed, [id]);
        for revision in [2, 3] {
            assert_eq!(
                next_event.try_recv().unwrap(),
                ChangeEvent {
                    id,
                    revision,
                    source: ChangeSource::Agent,
                    kind: ChangeKind::Pending
                }
            );
        }
        if approved {
            assert_eq!(
                next_event.try_recv().unwrap().kind,
                ChangeKind::Action("first".into())
            );
        }
        assert!(next_event.try_recv().is_err());
    }
}

#[test]
fn pending_clears_on_timeout() {
    let ui = Ui::new();
    let target = ui.mount(Confirming);
    let approvals = Approvals::new().timeout(Duration::from_millis(20));
    let _registration = ui.require_approval(&approvals);
    let read = ui.clone();
    let _listener = approvals.on_request(move |request| {
        assert_eq!(
            read.component(request.component)
                .unwrap()
                .pending
                .as_deref(),
            Some("first")
        );
    });
    assert_eq!(
        target.invoke("first", (), ChangeSource::Agent),
        Err(InvokeError::Denied(
            "no answer from a person within 20ms".into()
        ))
    );
    let info = ui.component(target.id()).unwrap();
    assert_eq!(info.pending, None);
    assert_eq!(info.error, None);
    assert_eq!(info.revision, 3);
}

#[test]
fn pending_tracks_overlapping_waits() {
    let ui = Ui::new();
    let target = ui.mount(Confirming);
    let pending = || ui.component(target.id()).unwrap().pending;
    let approvals = Approvals::new().timeout(Duration::from_secs(5));
    let _registration = ui.require_approval(&approvals);
    let (tx, rx) = mpsc::channel();
    let _listener = approvals.on_request(move |request| tx.send(request.id).unwrap());
    for last_started_finishes_first in [true, false] {
        thread::scope(|scope| {
            let first = scope.spawn(|| target.invoke("first", (), ChangeSource::Agent));
            let first_id = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let second = scope.spawn(|| target.invoke("second", (), ChangeSource::Agent));
            let second_id = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(pending().as_deref(), Some("second"));
            let (id, worker, remaining, remaining_worker, action) = if last_started_finishes_first {
                (second_id, second, first_id, first, "first")
            } else {
                (first_id, first, second_id, second, "second")
            };
            assert!(approvals.approve(id));
            worker.join().unwrap().unwrap();
            assert_eq!(pending().as_deref(), Some(action));
            assert!(approvals.approve(remaining));
            remaining_worker.join().unwrap().unwrap();
            assert_eq!(pending(), None);
        });
    }
}

#[test]
fn callbacks_observe_committed_state() {
    let ui = Ui::new();
    let h = ui.mount(Counter::default());
    let read = h.clone();
    let sub = ui.subscribe(move |e| {
        assert_eq!(read.read(|c| c.0.get()), Some(3));
        assert_eq!(read.ui().component(e.id).unwrap().revision, e.revision);
    });
    h.invoke("add", (3,), ChangeSource::User).unwrap();
    drop(sub);
    let changed = h.clone();
    let hook = ui.intercept(move |_| {
        changed.update(ChangeSource::Program, |c| c.0.set(0));
        Decision::Allow
    });
    assert_eq!(
        h.invoke("reset", (), ChangeSource::User),
        Err(ActionError::Disabled("reset".into()).into())
    );
    drop(hook);
    let removed = h.clone();
    let _hook = ui.intercept(move |_| {
        removed.clone().unmount();
        Decision::Allow
    });
    assert!(matches!(
        h.invoke("add", (1,), ChangeSource::Program),
        Err(InvokeError::Resolve(_))
    ));
    assert_eq!(ui.revision(), 4);
}
#[test]
fn ref_resolution_priorities() {
    let ui = Ui::new();
    let a = ui.mount(Counter::default()).label("Score");
    assert_eq!(ui.resolve("counter"), Ok(a.id()));
    let b = ui.mount(Counter::default()).label("score");
    let ambiguous = |q: &str, labels: [&str; 2]| {
        Err(ResolveError::Ambiguous {
            query: q.to_owned(),
            candidates: vec![a.id(), b.id()],
            described: vec![
                format!("{} {}", labels[0], a.id()),
                format!("{} {}", labels[1], b.id()),
            ],
        })
    };
    assert_eq!(ui.resolve("Score"), Ok(a.id()));
    assert_eq!(ui.resolve("score"), Ok(b.id()));
    assert_eq!(ui.resolve("SCORE"), ambiguous("SCORE", ["Score", "score"]));
    assert_eq!(
        ui.resolve("counter"),
        ambiguous("counter", ["Score", "score"])
    );
    b.set_label("Score");
    assert_eq!(ui.resolve("Score"), ambiguous("Score", ["Score", "Score"]));
    b.set_label("COUNTER");
    assert_eq!(ui.resolve("counter"), Ok(b.id()));
    assert_eq!(a.id().to_string(), "@1");
    for s in ["1", "@1"] {
        assert_eq!(s.parse(), Ok(a.id()));
    }
    assert_eq!(ui.resolve(String::from("@1")), Ok(a.id()));
    assert_eq!(ui.resolve("1"), Err(ResolveError::NotFound("1".into())));
    a.unmount();
    assert_eq!(ui.resolve("@1"), Err(ResolveError::NotFound("@1".into())));
}

#[test]
fn scoped_refs_and_agent_candidates() {
    let ui = Ui::new();
    let settings = ui
        .mount(Counter::default())
        .label("Volume")
        .section("Settings");
    let audio = ui
        .mount(Counter::default())
        .label("Volume")
        .section("Audio");
    let hidden = ui
        .mount(Counter::default())
        .label("Volume")
        .section("Settings");
    hidden.hide_from_agents();
    let resolve = |reference| ui.resolve_for(reference, ChangeSource::Agent);

    let error = resolve("Volume").unwrap_err();
    assert_eq!(
        error.to_string(),
        "`Volume` is ambiguous: Settings > Volume @1, Audio > Volume @2"
    );
    assert!(matches!(
        error,
        ResolveError::Ambiguous { candidates, .. } if candidates == [settings.id(), audio.id()]
    ));
    assert_eq!(resolve("Settings > Volume"), Ok(settings.id()));
    assert_eq!(resolve("settings > volume"), Ok(settings.id()));
    assert_eq!(resolve("Audio > VOLUME"), Ok(audio.id()));
    assert!(matches!(
        ui.resolve("Settings > Volume"),
        Err(ResolveError::Ambiguous { candidates, .. }) if candidates == [settings.id(), hidden.id()]
    ));
    settings.set_section(None);
    assert_eq!(
        resolve("Settings > Volume"),
        Err(ResolveError::SectionNotFound {
            section: "Settings".into(),
            sections: vec!["Audio".into()],
        })
    );
    assert_eq!(ui.component(settings.id()).unwrap().section, None);
}

#[test]
fn section_passes_choose_the_scope_before_matching_labels() {
    let ui = Ui::new();
    ui.mount(Counter::default())
        .label("Balance")
        .section("Audio Mixer");
    let upper = ui
        .mount(Counter::default())
        .label("Volume")
        .section("AUDIO MIXER");
    let cafe = ui.mount(Counter::default()).label("Volume").section("Café");
    ui.mount(Counter::default())
        .label("Balance")
        .section("Cafe");

    assert_eq!(ui.resolve("AUDIO MIXER > volume"), Ok(upper.id()));
    assert_eq!(ui.resolve("audio mixer > volume"), Ok(upper.id()));
    assert_eq!(ui.resolve("CAFÉ > volume"), Ok(cafe.id()));
    assert_eq!(
        ui.resolve("cafe > volume"),
        Err(ResolveError::NotFound("cafe > volume".into()))
    );
    assert_eq!(ui.resolve("Càfe > volume"), Ok(cafe.id()));
    assert_eq!(
        ui.resolve("Mixer > volume").unwrap_err().to_string(),
        "no section matches `Mixer` (sections: AUDIO MIXER, Audio Mixer, Cafe, Café)"
    );
}

#[test]
fn folded_and_whole_word_label_resolution() {
    let ui = Ui::new();
    let cafe = ui
        .mount(Counter::default())
        .label("Café")
        .section("Settings");
    let volume = ui.mount(Counter::default()).label("Master volume");
    let size = ui.mount(Counter::default()).label("Größe");

    for reference in ["cafe", "CAFÉ", "Cafe\u{301}", "Settings > cafe"] {
        assert_eq!(ui.resolve(reference), Ok(cafe.id()));
    }
    assert_eq!(ui.resolve("größe"), Ok(size.id()));
    assert_eq!(ui.resolve("volume"), Ok(volume.id()));
    assert_eq!(ui.resolve("vol"), Err(ResolveError::NotFound("vol".into())));
    assert_eq!(
        ui.resolve("Settings > volume"),
        Err(ResolveError::NotFound("Settings > volume".into()))
    );

    let cafe_menu = ui.mount(Counter::default()).label("Café menu");
    let volume_menu = ui.mount(Counter::default()).label("Volume: menu");
    assert_eq!(ui.resolve("cafe"), Ok(cafe.id()));
    assert_eq!(ui.resolve("cafe menu"), Ok(cafe_menu.id()));
    assert!(matches!(
        ui.resolve("volume"),
        Err(ResolveError::Ambiguous { candidates, .. }) if candidates == [volume.id(), volume_menu.id()]
    ));
}

#[test]
fn bounded_removals() {
    let ui = Ui::new();
    for _ in 0..1025 {
        ui.mount(Counter::default()).unmount();
    }
    let changes = ui.changes_since(0);
    assert_eq!(changes.removed.len(), 1024);
    assert_eq!(changes.removed[0].get(), 2);
    assert!(changes.changed.is_empty());
}
#[test]
fn poisoned_component_recovers() {
    let ui = Ui::new();
    let h = ui.mount(Counter::default());
    assert!(
        catch_unwind(AssertUnwindSafe(
            || h.update(ChangeSource::User, |_| panic!("poison"))
        ))
        .is_err()
    );
    assert_eq!(h.read(|c| c.0.get()), Some(0));
    assert_eq!(
        h.invoke("add", (1,), ChangeSource::User).unwrap(),
        Value::from(1)
    );
}
#[test]
fn thread_safe_and_concurrent() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Ui>();
    assert_send_sync::<Handle<Counter>>();
    let ui = Ui::new();
    let h = ui.mount(Counter::default());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..100 {
                    h.invoke("add", (1,), ChangeSource::Agent).unwrap();
                }
            });
        }
    });
    assert_eq!(h.read(|c| c.0.get()), Some(400));
    assert_eq!(ui.component(h.id()).unwrap().revision, 401);
}
#[test]
fn query_window_and_argument_decoding() {
    let ui = Ui::new();
    let h = ui.mount(Counter(Cell::new(55)));
    let page = |from, limit| {
        ui.query(
            h.id(),
            &Query {
                text: None,
                from,
                limit,
            },
        )
        .unwrap()
        .unwrap()
    };
    assert_eq!(page(0, 0).items.len(), 50);
    assert_eq!(page(0, 100).next, Some(50));
    assert_eq!(
        page(50, 10),
        Page {
            items: (50..55).map(Value::from).collect(),
            total: 55,
            next: None
        }
    );
    assert!(page(usize::MAX, 10).items.is_empty());
    let args = Args::from((1, "two", true, 4.0));
    assert_eq!(args.len(), 4);
    assert_eq!(args.get_opt::<u32>(4, "x"), Ok(None));
    assert!(matches!(
        args.get_opt::<u32>(1, "x"),
        Err(ActionError::InvalidArg { name: "x", .. })
    ));
}
