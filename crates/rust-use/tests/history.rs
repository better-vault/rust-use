//! History through the facade, typed batches, and compact scripts.
#![cfg(all(feature = "agent", feature = "macros"))]

use rust_use::ChangeKind;
use rust_use::prelude::*;
use std::sync::{Arc, Mutex, PoisonError};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Primitive)]
#[primitive(checkpoint)]
struct Meter {
    #[agent(value)]
    level: u8,
}

#[actions]
impl Meter {
    /// Set the level.
    fn set(&mut self, level: u8) {
        self.level = level;
    }
}

#[derive(Primitive)]
#[primitive(no_actions)]
struct Slider {
    #[behavior]
    range: Range,
}

#[test]
fn undo_restores_the_whole_act_in_reverse_change_order() -> TestResult {
    let ui = Ui::new();
    let first = ui.mount(Meter { level: 1 });
    let second = ui.mount(Meter { level: 2 });
    let history = History::new();
    let _registration = ui.record_history(&history);
    let agent = ui.agent();

    agent.act("@1 set 3; @2 set 4")?;
    assert_eq!(history.len(), 1);
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = events.clone();
    let _listener = ui.subscribe(move |event| {
        captured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event.clone());
    });

    let undone = agent.act("# restore the batch\nundo # both meters")?;
    assert_eq!(
        undone.to_string(),
        "ok\nundone 2 components\nrev 6\n@1 meter =1 !set(level:int)\n@2 meter =2 !set(level:int)"
    );
    assert_eq!(
        undone.undone.ok_or("missing undo report")?.components,
        [second.id(), first.id()]
    );
    assert_eq!(first.read(|m| m.level), Some(1));
    assert_eq!(second.read(|m| m.level), Some(2));
    assert_eq!(agent.diff().to_string(), "rev 6");
    assert!(history.is_empty());
    assert_eq!(
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|event| (event.id, event.source, &event.kind))
            .collect::<Vec<_>>(),
        [
            (second.id(), ChangeSource::Agent, &ChangeKind::Restored),
            (first.id(), ChangeSource::Agent, &ChangeKind::Restored),
        ],
    );
    Ok(())
}

#[test]
fn an_intervening_person_change_prevents_every_restore() -> TestResult {
    let ui = Ui::new();
    let first = ui.mount(Meter { level: 1 });
    let second = ui.mount(Meter { level: 2 });
    let history = History::new();
    let _registration = ui.record_history(&history);
    let agent = ui.agent();
    agent.act("@1 set 3; @2 set 4")?;
    first.update(ChangeSource::User, |m| m.level = 9);
    let revision = ui.revision();

    assert_eq!(
        history.undo_agent(&ui),
        Err(UndoError::Conflict {
            component: first.id()
        })
    );
    assert_eq!(ui.revision(), revision);
    assert_eq!(second.read(|m| m.level), Some(4));
    assert_eq!(first.read(|m| m.level), Some(9));
    assert_eq!(history.len(), 1);
    Ok(())
}

#[test]
fn one_uncheckpointed_component_makes_the_whole_act_not_undoable() -> TestResult {
    let ui = Ui::new();
    let meter = ui.mount(Meter { level: 1 });
    let slider = ui.mount(Slider {
        range: Range::new(0.0, 100.0),
    });
    let history = History::new();
    let _registration = ui.record_history(&history);

    ui.agent().act("@1 set 3; @2 set 50")?;
    assert_eq!(history.len(), 1);
    assert_eq!(
        history.undo_agent(&ui),
        Err(UndoError::NotUndoable {
            component: slider.id()
        })
    );
    assert_eq!(meter.read(|m| m.level), Some(3));
    Ok(())
}

#[test]
fn consecutive_undos_use_the_same_component_and_respect_capacity() -> TestResult {
    let ui = Ui::new();
    let meter = ui.mount(Meter { level: 0 });
    let history = History::new().capacity(2);
    let _registration = ui.record_history(&history);
    let agent = ui.agent();

    agent.act("meter set 1")?;
    agent.act("atomic; meter set 2; meter set 3")?;
    agent.act(step(meter.id(), "set", (4,)))?;
    assert_eq!(history.len(), 2);
    let newest = history.undo_agent(&ui)?;
    assert_eq!(meter.read(|m| m.level), Some(3));
    let previous = history.undo_agent(&ui)?;
    assert_eq!(meter.read(|m| m.level), Some(1));
    assert!(newest.act > previous.act);
    assert_eq!(agent.handle("undo"), "err undo: nothing to undo");
    Ok(())
}

#[test]
fn undo_does_not_rebase_past_an_external_write() -> TestResult {
    let ui = Ui::new();
    let meter = ui.mount(Meter { level: 0 });
    let history = History::new();
    let _registration = ui.record_history(&history);
    let agent = ui.agent();

    agent.act("meter set 1")?;
    meter.update(ChangeSource::User, |m| m.level = 2);
    agent.act("meter set 3")?;
    history.undo_agent(&ui)?;
    assert_eq!(meter.read(|m| m.level), Some(2));
    assert_eq!(
        history.undo_agent(&ui),
        Err(UndoError::Conflict {
            component: meter.id()
        })
    );
    Ok(())
}

#[test]
fn undo_obeys_registry_policy_and_rejects_mixed_scripts() -> TestResult {
    let ui = Ui::new();
    let meter = ui.mount(Meter { level: 0 });
    let agent = ui.agent().allow(|req| req.action != "undo");
    assert_eq!(
        agent.handle("undo"),
        "err undo: history is off (Ui::record_history)"
    );
    let history = History::new();
    let _registration = ui.record_history(&history);
    assert!(agent.act("meter set 1; undo").is_err());
    assert!(history.is_empty());

    agent.act("meter set 1")?;
    assert_eq!(agent.handle("undo"), "err undo: denied: denied");
    assert_eq!(meter.read(|m| m.level), Some(1));
    drop(agent);
    let component = meter.id();
    meter.unmount();
    assert_eq!(
        history.undo_agent(&ui),
        Err(UndoError::Unmounted { component })
    );
    Ok(())
}

#[test]
fn subscriber_writes_during_an_act_are_not_absorbed_into_history() -> TestResult {
    let ui = Ui::new();
    let meter = ui.mount(Meter { level: 0 });
    let history = History::new();
    let _registration = ui.record_history(&history);
    let observed = meter.clone();
    let _subscriber = ui.subscribe(move |event| {
        if matches!(event.kind, ChangeKind::Action(_)) && event.source == ChangeSource::Agent {
            observed.update(ChangeSource::User, |m| m.level = 9);
        }
    });
    ui.agent().act("meter set 1")?;
    assert_eq!(
        history.undo_agent(&ui),
        Err(UndoError::Conflict {
            component: meter.id()
        })
    );
    assert_eq!(meter.read(|m| m.level), Some(9));
    Ok(())
}
