//! Compile and run the Rust examples added to the README for 0.3.

#[cfg(all(feature = "agent", feature = "macros"))]
#[test]
fn record_history_for_undo() -> Result<(), Box<dyn std::error::Error>> {
    use rust_use::prelude::*;

    #[derive(Clone, Default, Primitive)]
    #[primitive(no_actions, checkpoint)]
    struct Switch {
        #[behavior]
        toggle: Toggle,
    }

    let ui = rust_use::Ui::new();
    let history = rust_use::History::new();
    let _recording = ui.record_history(&history);

    let mute = ui.mount(Switch::default()).label("Mute");
    let agent = ui.agent();
    agent.act("Mute toggle")?;
    agent.act("undo")?;
    assert_eq!(mute.read(|mute| mute.toggle.is_on()), Some(false));
    Ok(())
}

#[cfg(all(feature = "testing", feature = "macros"))]
mod testing {
    use rust_use::prelude::*;
    use rust_use::testing::{Harness, assert_line};

    #[test]
    fn agent_can_mute() {
        #[derive(Primitive, Default)]
        #[primitive(no_actions)]
        struct MuteButton {
            #[behavior]
            toggle: Toggle,
        }

        let harness = Harness::new();
        harness.mount(MuteButton::default(), "Mute");
        harness.act_ok("Mute toggle");
        assert_line!(
            harness,
            "Mute",
            r#"@1 mute-button "Mute" =true !toggle !set(on:bool)"#
        );
    }
}
