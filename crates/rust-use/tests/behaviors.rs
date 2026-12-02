//! Embed each built-in behavior in a primitive and drive its public agent interface.
#![cfg(feature = "macros")]

use rust_use::prelude::*;
use rust_use::{InvokeError, ToastMessage};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Primitive)]
#[primitive(no_actions)]
struct Control<B: Behavior> {
    #[behavior]
    input: B,
}

struct Mounted<B: Behavior> {
    ui: Ui,
    control: Handle<Control<B>>,
}
impl<B: Behavior> Mounted<B> {
    fn new(input: B) -> Self {
        let ui = Ui::new();
        let control = ui.mount(Control { input });
        Self { ui, control }
    }
    fn act(&self, name: &str, args: impl Into<Args>) -> Result<Value, InvokeError> {
        self.ui
            .invoke(self.control.id(), name, args, ChangeSource::Agent)
    }
    fn check(&self, expected: &Describe, names: &[&str]) -> Result<(), InvokeError> {
        let info = self.ui.component(self.control.id())?;
        assert_eq!(&info.describe, expected);
        assert_eq!(
            info.actions.iter().map(|s| s.name).collect::<Vec<_>>(),
            names
        );
        Ok(())
    }
}

#[test]
fn press() -> Result<(), InvokeError> {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let mut press = Press::new().on_press(move || {
        seen.fetch_add(1, Ordering::Relaxed);
    });
    press.set_pressed(true);
    let button = Mounted::new(press);
    button.act("press", ())?;
    button.check(Describe::new().flag("pressed", true), &["press"])?;
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(button.control.read(|c| c.input.presses), Some(1));
    Ok(())
}
#[test]
fn toggle() -> Result<(), InvokeError> {
    let switch = Mounted::new(Toggle::default());
    switch.act("toggle", ())?;
    switch.check(Describe::new().value(true), &["toggle", "set"])?;
    switch.act("set", (false,))?;
    switch.check(Describe::new().value(false), &["toggle", "set"])
}
#[test]
fn field() -> Result<(), InvokeError> {
    let field = Mounted::new(Field::new(0).with_validator(|v| {
        if *v < 0 {
            Err("negative".into())
        } else {
            Ok(())
        }
    }));
    field.act("set", (12,))?;
    assert_eq!(
        field.act("set", (-1,)),
        Err(ActionError::Rejected("negative".into()).into())
    );
    field.check(Describe::new().value(12), &["set"])
}

#[cfg(feature = "agent")]
#[test]
fn text_input_agent() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Primitive)]
    #[primitive(no_actions)]
    struct Search {
        #[behavior]
        input: TextInput,
    }

    let ui = Ui::new();
    let search = ui
        .mount(Search {
            input: TextInput::new()
                .max_len(8)
                .placeholder("Enter a search")
                .validate(|text| {
                    if text == "bad" {
                        Err("choose another term".into())
                    } else {
                        Ok(())
                    }
                }),
        })
        .label("Search");
    let agent = ui.agent();
    let empty_line = concat!(
        "@1 search \"Search\" =\"\" max=8 ",
        "!set(text) !insert(at:int,text) !select(from:int,to:int) !submit"
    );
    assert_eq!(agent.snapshot().to_string(), format!("rev 2\n{empty_line}"));
    assert!(matches!(
        agent.act("Search clear"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Disabled(name)),
            ..
        }) if name == "clear"
    ));

    agent.act("Search set héllo\nSearch insert 1 🦀\nSearch select 1 3")?;
    assert_eq!(
        agent.snapshot().to_string(),
        concat!(
            "rev 6\n@1 search \"Search\" =\"h🦀éllo\" sel=[1,3] max=8 ",
            "!set(text) !insert(at:int,text) !select(from:int,to:int) !clear !submit"
        )
    );
    assert_eq!(
        agent.act("Search submit")?.values,
        vec![(1, json!("h🦀éllo"))]
    );
    assert!(matches!(
        agent.act("Search set abcdefghi"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Rejected(reason)),
            diff,
            ..
        }) if reason == "too long: max 8 characters"
            && diff.changed.first().and_then(|c| c.error.as_deref()) == Some(reason.as_str())
    ));

    let agent = agent.allow(|request| {
        request.action != "set"
            || request.args.as_slice().first().and_then(Value::as_str) != Some("denied")
    });
    assert!(matches!(
        agent.act("Search set denied"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Denied(_),
            ..
        })
    ));
    let rejected_snapshot = concat!(
        "rev 9\n@1 search \"Search\" =bad error=\"choose another term\" max=8 ",
        "!set(text) !insert(at:int,text) !select(from:int,to:int) !clear !submit"
    );
    assert!(matches!(
        agent.act("Search set bad"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Rejected(reason)),
            diff,
            ..
        }) if reason == "choose another term" && diff.to_string() == rejected_snapshot
    ));
    assert_eq!(agent.snapshot().to_string(), rejected_snapshot);
    agent.act("Search clear")?;
    assert_eq!(
        agent.snapshot().to_string(),
        format!("rev 10\n{empty_line}")
    );
    assert_eq!(
        search.read(|search| search.input.history().to_vec()),
        Some(vec!["h🦀éllo".into()])
    );
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn inline_edit_agent() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = InlineEdit::new("original").validate(|text| {
        if text.is_empty() {
            Err("name is required".into())
        } else {
            Ok(())
        }
    });
    input.begin();
    input.set_draft("private draft");
    let editor = Mounted::new(input);
    let agent = editor.ui.agent();
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 1\n@1 control =original editing !edit(text) !cancel"
    );
    let rejected_snapshot =
        "rev 2\n@1 control =original editing error=\"name is required\" !edit(text) !cancel";
    assert!(matches!(
        agent.act(r#"@1 edit """#),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Rejected(reason)),
            diff,
            ..
        }) if reason == "name is required" && diff.to_string() == rejected_snapshot
    ));
    assert_eq!(agent.snapshot().to_string(), rejected_snapshot);
    agent.act("@1 cancel")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 control =original !edit(text)"
    );
    assert!(matches!(
        agent.act("@1 cancel"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Disabled(name)),
            ..
        }) if name == "cancel"
    ));
    editor.control.update(ChangeSource::User, |control| {
        control.input.begin();
        control.input.set_draft("another draft");
    });
    agent.act("@1 edit updated")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 6\n@1 control =updated !edit(text)"
    );
    assert_eq!(
        editor.control.read(|control| control.input.is_editing()),
        Some(false)
    );
    Ok(())
}

#[test]
fn selection() -> Result<(), InvokeError> {
    let single = Mounted::new(Selection::<u8>::default());
    single.check(&Describe::new(), &["select"])?;
    assert_eq!(
        single.act("clear", ()),
        Err(ActionError::Disabled("clear".into()).into())
    );
    single.act("select", (4,))?;
    single.check(Describe::new().attr("sel", 4), &["select", "clear"])?;
    assert_eq!(
        single.act("deselect", (4,)),
        Err(ActionError::Disabled("deselect".into()).into())
    );
    let multi = Mounted::new(Selection::<u8>::new(SelectionMode::Multiple));
    for key in [3, 5, 3] {
        multi.act("select", (key,))?;
    }
    multi.check(
        Describe::new().attr("sel", [3, 5]),
        &["select", "deselect", "clear"],
    )?;
    multi.act("deselect", (3,))?;
    multi.check(
        Describe::new().attr("sel", [5]),
        &["select", "deselect", "clear"],
    )?;
    multi.act("clear", ())?;
    multi.check(&Describe::new(), &["select", "deselect"])
}
#[test]
#[allow(
    clippy::float_cmp,
    reason = "The expected values are exactly representable."
)]
fn range() {
    let mut range = Range::new(0.0, 100.0).step(5.0);
    assert_eq!(range.bounds(), (0.0, 0.0));
    assert_eq!(range.set(12.0), 10.0);
    assert_eq!(range.set(13.0), 15.0);
    range.increment();
    assert_eq!(range.value(), 20.0);
    range.decrement();
    assert_eq!(range.value(), 15.0);
    assert_eq!(range.set(-1.0), 0.0);
    assert_eq!(range.set(101.0), 100.0);
    assert_eq!(range.set(f64::NAN), 100.0);

    let mut offset = Range::new(2.0, 14.0).step(5.0);
    assert_eq!(offset.set(9.0), 7.0);
    assert_eq!(offset.set(15.0), 14.0);

    let mut continuous = Range::new(0.0, 1.0).step(0.0);
    assert_eq!(continuous.set(0.375), 0.375);
    let mut describe = Describe::new();
    continuous.describe(&mut describe);
    assert_eq!(
        &describe,
        Describe::new()
            .value(0.375)
            .attr("min", 0)
            .attr("max", 1)
            .attr("step", 0)
    );
}

#[test]
#[allow(
    clippy::float_cmp,
    reason = "The expected values are exactly representable."
)]
fn range_span() -> Result<(), ActionError> {
    let mut range = Range::new(0.0, 100.0).step(5.0).span(79.0, 21.0);
    assert_eq!(range.bounds(), (20.0, 80.0));
    assert_eq!(range.set_span(21.0, 19.0)?, (20.0, 20.0));
    assert!(matches!(
        range.set_span(25.0, 15.0),
        Err(ActionError::Rejected(_))
    ));
    assert!(matches!(
        range.set_span(10.0, f64::NAN),
        Err(ActionError::InvalidArg { name: "end", .. })
    ));
    assert_eq!(range.bounds(), (20.0, 20.0));
    assert_eq!(range.set(30.0), 20.0);
    range.decrement();
    assert_eq!(range.bounds(), (15.0, 20.0));
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn range_agent() -> Result<(), Box<dyn std::error::Error>> {
    let slider = Mounted::new(Range::new(0.0, 100.0));
    let agent = slider.ui.agent();
    agent.act("@1 set 40")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 2\n@1 control =40 min=0 max=100 !set(value:float)"
    );
    assert_eq!(
        slider.act("set_span", (20, 80)),
        Err(ActionError::Disabled("set_span".into()).into())
    );
    assert!(matches!(
        slider.act("set", (f64::NAN,)),
        Err(InvokeError::Action(ActionError::InvalidArg {
            name: "value",
            ..
        }))
    ));
    assert!(matches!(
        agent.act("@1 set NaN"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::InvalidArg { name: "value", .. }),
            ..
        })
    ));
    let reply = agent.act("@1 set 150")?;
    assert_eq!(reply.values, vec![(1, json!(100))]);
    assert!(reply.to_string().starts_with("ok\n=> 1 100\n"));

    let slider = Mounted::new(Range::new(0.0, 100.0).step(5.0).span(0.0, 100.0));
    let agent = slider.ui.agent();
    agent.act("@1 set_span 21 81")?;
    assert_eq!(
        agent.snapshot().to_string(),
        concat!(
            "rev 2\n@1 control =[20,80] min=0 max=100 step=5 ",
            "!set(value:float) !set_span(start:float,end:float)"
        )
    );
    Ok(())
}

#[test]
fn tabs() -> Result<(), ActionError> {
    let mut tabs = Tabs::new(["a", "b", "c"]);
    assert_eq!(tabs.tabs(), &["a", "b", "c"]);
    assert_eq!(tabs.selected(), "a");
    tabs.prev();
    assert_eq!(tabs.selected(), "c");
    tabs.next();
    assert_eq!(tabs.selected(), "a");
    tabs.select("b")?;
    assert!(tabs.is_visible("b"));
    assert!(!tabs.is_visible("a"));

    let mut empty = Tabs::new([] as [&str; 0]);
    empty.next();
    empty.prev();
    assert_eq!(empty.selected(), "");
    assert!(!empty.is_visible(""));
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn tabs_agent() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Mounted::new(Tabs::new(["a", "b", "c"]));
    let agent = settings.ui.agent();
    agent.act("@1 select b")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 2\n@1 control =b tabs=[a,b,c] !select(tab)"
    );
    assert_eq!(
        agent.act("@1 select d").err().map(|err| err.to_string()),
        Some("step 1: unknown tab `d` (available: [\"a\", \"b\", \"c\"])".into())
    );
    assert_eq!(
        settings.control.read(|c| c.input.is_visible("b")),
        Some(true)
    );
    Ok(())
}

#[test]
fn list() -> Result<(), InvokeError> {
    let list = Mounted::new(List::new(vec!["Lemon", "Lime", "Pear"]));
    list.act("move", (1, 0))?;
    list.check(Describe::new().attr("n", 3), &["move"])?;
    let page = list.ui.query(
        list.control.id(),
        &Query {
            text: Some("L".into()),
            from: 0,
            limit: 1,
        },
    )?;
    assert_eq!(
        page,
        Some(Page {
            items: vec![json!("Lime")],
            total: 2,
            next: Some(1)
        })
    );
    Ok(())
}

#[test]
fn combobox_typed() -> Result<(), ActionError> {
    let mut country = Combobox::new(vec!["Sweden", "Switzerland"]);
    assert_eq!(country.options().items, ["Sweden", "Switzerland"]);
    assert_eq!(country.value(), None);
    assert_eq!(country.text(), None);
    assert!(!country.is_open());

    country.open();
    assert!(matches!(
        country.pick("sweden"),
        Err(ActionError::Rejected(_))
    ));
    assert!(country.is_open());
    assert_eq!(country.value(), None);
    country.pick("Sweden")?;
    assert_eq!(country.value(), Some(&"Sweden"));
    assert!(!country.is_open());

    country.open();
    country.close();
    assert_eq!(country.value(), Some(&"Sweden"));
    assert!(!country.is_open());
    country.clear();
    assert_eq!(country.value(), None);
    Ok(())
}

#[test]
fn combobox_picks_and_suggests_matching_options() -> Result<(), InvokeError> {
    let options = [
        "North",
        "north",
        "Northeast",
        "Northwest",
        "Far North",
        "True North",
        "South",
    ];
    let mut box_input = Combobox::new(options.map(str::to_owned).to_vec());
    box_input.open();
    let choice = Mounted::new(box_input);
    choice.check(
        Describe::new().attr("n", options.len()).flag("open", true),
        &["pick"],
    )?;
    assert!(matches!(
        choice.act("pick", ("nort",)),
        Err(InvokeError::Action(ActionError::Rejected(reason)))
            if reason.ends_with(r#"["North","north","Northeast","Northwest","Far North"]"#)
    ));
    assert_eq!(
        choice.ui.query(
            choice.control.id(),
            &Query {
                text: Some("nort".into()),
                from: 4,
                limit: 1,
            }
        )?,
        Some(Page {
            items: vec![json!("Far North")],
            total: 6,
            next: Some(5)
        }),
    );

    for (input, expected) in [("north", "north"), ("NORTH", "North")] {
        choice.act("pick", (input,))?;
        choice.check(
            Describe::new().value(expected).attr("n", options.len()),
            &["pick", "clear"],
        )?;
        assert_eq!(
            choice.control.read(|c| c.input.value().cloned()),
            Some(Some(expected.to_owned())),
        );
    }
    choice.act("clear", ())?;
    choice.check(Describe::new().attr("n", options.len()), &["pick"])?;

    let number = Mounted::new(Combobox::new(vec![12, 123]));
    number.act("pick", (12,))?;
    assert_eq!(
        number.control.read(|c| c.input.value().copied()),
        Some(Some(12))
    );
    assert!(matches!(
        number.act("pick", ("12",)),
        Err(InvokeError::Action(ActionError::Rejected(reason))) if reason.ends_with("[12,123]")
    ));
    Ok(())
}

#[test]
fn combobox_free_text_and_clear_are_gated() -> Result<(), InvokeError> {
    let options = vec!["Sweden".to_owned()];
    let locked = Mounted::new(Combobox::new(options.clone()));
    assert_eq!(
        locked.act("type", ("Elsewhere",)),
        Err(ActionError::Disabled("type".into()).into())
    );

    let editable = Mounted::new(Combobox::new(options).free_text(true));
    editable.check(Describe::new().attr("n", 1), &["pick", "type"])?;
    assert_eq!(
        editable.act("clear", ()),
        Err(ActionError::Disabled("clear".into()).into())
    );
    editable.act("pick", ("Sweden",))?;
    for text in ["Elsewhere", ""] {
        editable.act("type", (text,))?;
        editable.check(
            Describe::new().value(text).attr("n", 1),
            &["pick", "type", "clear"],
        )?;
        assert_eq!(
            editable
                .control
                .read(|c| (c.input.value().cloned(), c.input.text().map(str::to_owned))),
            Some((None, Some(text.to_owned()))),
        );
    }
    editable.act("pick", ("sweden",))?;
    assert_eq!(
        editable.control.read(|c| c.input.text().is_none()),
        Some(true)
    );
    editable.act("type", ("Elsewhere",))?;
    editable.act("clear", ())?;
    editable.check(Describe::new().attr("n", 1), &["pick", "type"])
}

#[test]
fn transfer() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Primitive)]
    #[primitive(no_actions)]
    struct Kanban {
        #[behavior]
        board: Transfer<String>,
    }

    let ui = Ui::new();
    let kanban = ui
        .mount(Kanban {
            board: Transfer::new()
                .with_list("todo", vec!["Fix login".into(), "Write tests".into()])
                .with_list("done", vec!["Add lint".into()]),
        })
        .label("board");
    assert!(matches!(
        ui.invoke("board", "move", ("Fix login", "done", -1), ChangeSource::Agent),
        Err(InvokeError::Action(ActionError::Rejected(reason))) if reason.contains("out of range")
    ));
    assert!(matches!(
        ui.invoke("board", "move", ("Missing item", "done"), ChangeSource::Agent),
        Err(InvokeError::Action(ActionError::Rejected(reason))) if reason.contains("item not found")
    ));
    ui.invoke(
        "board",
        "move",
        ("Write tests", "done", 0),
        ChangeSource::Agent,
    )?;
    assert_eq!(
        kanban.read(|k| k.board.list("done").map(<[String]>::to_vec)),
        Some(Some(vec!["Write tests".into(), "Add lint".into()]))
    );

    #[cfg(feature = "agent")]
    {
        let agent = ui.agent();
        agent.act(r#"board move "Fix login" done"#)?;
        assert_eq!(
            agent.snapshot().to_string(),
            "rev 6\n@1 kanban \"board\" todo=0 done=3 !move(item:any,to,at:int?) ?query"
        );
        assert_eq!(
            kanban.read(|k| k.board.list("done").map(<[String]>::to_vec)),
            Some(Some(vec![
                "Write tests".into(),
                "Add lint".into(),
                "Fix login".into()
            ]))
        );
    }
    Ok(())
}

#[test]
fn roving_focus() -> Result<(), InvokeError> {
    let focus = Mounted::new(RovingFocus::new(Orientation::Horizontal, 2));
    focus.check(&Describe::new(), &["focus"])?;
    focus.act("focus", (1,))?;
    focus.check(Describe::new().attr("focus", 1), &["focus"])
}

#[cfg(feature = "agent")]
#[test]
fn viewport_agent() -> Result<(), Box<dyn std::error::Error>> {
    let viewport = Mounted::new(Viewport::new(10.0));
    let agent = viewport.ui.agent();
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 1\n@1 control rows=0 !scroll_to(index:int)"
    );
    viewport.control.update(ChangeSource::User, |control| {
        control.input.set_rows(10);
        control.input.set_height(25.0);
    });
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 2\n@1 control rows=10 top=0 !scroll_to(index:int)"
    );
    assert_eq!(
        agent.act("@1 scroll_to 9")?.to_string(),
        "ok\nrev 3\n@1 control rows=10 top=7 bottom !scroll_to(index:int)"
    );
    assert_eq!(
        viewport
            .control
            .read(|control| control.input.visible_range()),
        Some(7..10)
    );
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 control rows=10 top=7 bottom !scroll_to(index:int)"
    );
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn resize_agent() -> Result<(), Box<dyn std::error::Error>> {
    let resize = Mounted::new(
        Resize::new(300.0)
            .pane("sidebar", 100.25, 50.0, 125.0)
            .pane("content", 199.75, 175.0, 250.0),
    );
    let agent = resize.ui.agent();
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 1\n@1 control sidebar=100 content=200 !set(pane,size:float)"
    );
    assert_eq!(
        agent.act("@1 set sidebar 115.5")?.to_string(),
        "ok\n=> 1 115.5\nrev 2\n@1 control sidebar=116 content=185 !set(pane,size:float)"
    );
    assert_eq!(
        agent.act("@1 set sidebar 130")?.to_string(),
        "ok\n=> 1 125\nrev 3\n@1 control sidebar=125 content=175 !set(pane,size:float)"
    );
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 control sidebar=125 content=175 !set(pane,size:float)"
    );
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn file_tree() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Default)]
    struct FileData;

    #[derive(Primitive)]
    #[primitive(no_actions)]
    struct FileTree {
        #[behavior]
        tree: Tree<FileData>,
    }

    let ui = Ui::new();
    let files = ui
        .mount(FileTree {
            tree: Tree::from_paths(["src/agent/format.rs", "src/lib.rs", "README.md"]),
        })
        .label("files");
    let agent = ui.agent();
    assert_eq!(
        agent.handle("query files format"),
        "src/agent/format.rs\ntotal 1"
    );
    assert_eq!(files.read(|f| f.tree.is_expanded("src")), Some(false));

    agent.act("files select src/agent/format.rs")?;
    assert_eq!(
        agent.snapshot().to_string(),
        concat!(
            "rev 3\n@1 file-tree \"files\" sel=src/agent/format.rs open=2 ",
            "!expand(path) !collapse(path) !select(path) !move(path,parent,at:int?) ?query"
        )
    );
    assert_eq!(
        files.read(|f| f.tree.selected().map(str::to_owned)),
        Some(Some("src/agent/format.rs".into()))
    );
    agent.act(r#"files move src/agent "" 0"#)?;
    assert_eq!(
        files.read(|f| f.tree.selected().map(str::to_owned)),
        Some(Some("agent/format.rs".into()))
    );
    Ok(())
}

#[test]
fn typeahead() -> Result<(), InvokeError> {
    let search = Mounted::new(Typeahead::default());
    assert!(matches!(
        search.act("type", ("x",)),
        Err(InvokeError::UnknownAction { .. })
    ));
    search.check(&Describe::new(), &[])
}
#[test]
fn popup() -> Result<(), InvokeError> {
    let menu = Mounted::new(Popup::default());
    menu.check(&Describe::new(), &["open"])?;
    menu.act("open", ())?;
    menu.check(Describe::new().flag("open", true), &["close"])?;
    assert_eq!(
        menu.act("open", ()),
        Err(ActionError::Disabled("open".into()).into())
    );
    menu.act("close", ())?;
    menu.check(&Describe::new(), &["open"])
}

#[cfg(feature = "agent")]
#[test]
fn menu_agent() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Primitive)]
    #[primitive(no_actions)]
    struct MainMenu {
        #[behavior]
        menu: Menu,
    }

    let ui = Ui::new();
    let main = ui
        .mount(MainMenu {
            menu: Menu::new()
                .item_with("File/Export/PDF", Some("⌘P"), true)
                .item("Edit/Undo"),
        })
        .label("Main");
    let agent = ui.agent();
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 2\n@1 main-menu \"Main\" n=2 !choose(path) !open ?query"
    );
    agent.act("Main choose File/Export/PDF")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 main-menu \"Main\" last=File/Export/PDF n=2 !choose(path) !open ?query"
    );
    assert_eq!(
        main.read(|main| main.menu.last_chosen().map(str::to_owned)),
        Some(Some("File/Export/PDF".into()))
    );
    agent.act("Main open")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 4\n@1 main-menu \"Main\" open last=File/Export/PDF n=2 !choose(path) !close ?query"
    );
    agent.act("Main close")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 5\n@1 main-menu \"Main\" last=File/Export/PDF n=2 !choose(path) !open ?query"
    );
    Ok(())
}

#[test]
fn dialog_typed() -> Result<(), Box<dyn std::error::Error>> {
    let answers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = answers.clone();
    let mut dialog = Dialog::new().on_close(move |result| {
        if let Ok(mut answers) = recorded.lock() {
            answers.push(result);
        }
    });
    assert!(dialog.is_modal());
    assert!(!dialog.is_open());
    assert_eq!(dialog.result(), None);
    assert_eq!(dialog.return_focus(), None);
    let closed = Err(ActionError::Rejected("the dialog is not open".into()));
    assert_eq!(dialog.confirm(), closed);
    assert_eq!(dialog.cancel(), closed);

    let target = Some("@42".parse::<ComponentId>()?);
    dialog.open(target);
    assert!(dialog.is_open());
    assert_eq!(dialog.return_focus(), target);
    dialog.confirm()?;
    assert!(!dialog.is_open());
    assert_eq!(dialog.result(), Some(true));
    assert_eq!(dialog.return_focus(), target);

    dialog.open(None);
    assert_eq!(dialog.result(), None);
    assert_eq!(dialog.return_focus(), None);
    dialog.cancel()?;
    assert!(!dialog.is_open());
    assert_eq!(dialog.result(), Some(false));
    assert!(!dialog.modal(false).is_modal());
    assert_eq!(
        answers.lock().ok().as_deref().map(Vec::as_slice),
        Some(&[true, false][..])
    );
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn dialog_agent() -> Result<(), Box<dyn std::error::Error>> {
    #[derive(Primitive)]
    #[primitive(no_actions)]
    struct ConfirmDelete {
        #[behavior]
        dialog: Dialog,
    }

    let ui = Ui::new();
    let mut dialog = Dialog::new();
    dialog.open(None);
    let prompt = ui.mount(ConfirmDelete { dialog }).label("Delete?");
    let agent = ui.agent();
    let open = r#"@1 confirm-delete "Delete?" open !confirm !cancel"#;
    assert_eq!(agent.snapshot().to_string(), format!("rev 2\n{open}"));
    assert!(matches!(
        agent.act("@1 open"),
        Err(rust_use::ActError::Step {
            source: InvokeError::UnknownAction { .. },
            ..
        })
    ));
    agent.act("@1 confirm")?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 confirm-delete \"Delete?\" result=true"
    );
    for action in ["confirm", "cancel"] {
        assert!(matches!(
            agent.act(format!("@1 {action}")),
            Err(rust_use::ActError::Step {
                source: InvokeError::Action(ActionError::Disabled(name)),
                ..
            }) if name == action
        ));
    }
    prompt.update(ChangeSource::User, |prompt| prompt.dialog.open(None));
    assert_eq!(agent.snapshot().to_string(), format!("rev 6\n{open}"));
    agent.act("@1 cancel")?;
    let snapshot = agent.snapshot();
    assert_eq!(
        snapshot.to_string(),
        "rev 7\n@1 confirm-delete \"Delete?\" result=false"
    );
    assert_eq!(
        snapshot.to_json()["components"][0]["attrs"]["result"],
        false
    );
    Ok(())
}

#[test]
fn toast_typed() -> Result<(), ActionError> {
    let mut toast = Toast::new().max(2);
    let oldest = toast.push("Old", ToastLevel::Info, None);
    let persistent = toast.push("Saved", ToastLevel::Success, None);
    let transient = toast.push("Retry", ToastLevel::Warning, Some(Duration::from_secs(1)));
    assert!(oldest < persistent && persistent < transient);
    assert_eq!(
        toast
            .messages()
            .map(|message: &ToastMessage| message.id)
            .collect::<Vec<_>>(),
        [persistent, transient]
    );
    assert_eq!(
        toast.dismiss(oldest),
        Err(ActionError::Rejected(format!("no message {oldest}")))
    );
    assert_eq!(toast.expire(Instant::now() + Duration::from_secs(2)), 1);
    assert_eq!(
        toast
            .messages()
            .map(|message| message.id)
            .collect::<Vec<_>>(),
        [persistent]
    );
    toast.dismiss(persistent)?;
    assert_eq!(toast.messages().count(), 0);

    let mut toast = Toast::default();
    let ids = ["One", "Two", "Three", "Four", "Five", "Six"]
        .map(|text| toast.push(text, ToastLevel::Info, None));
    assert_eq!(
        toast
            .messages()
            .map(|message| message.id)
            .collect::<Vec<_>>(),
        ids[1..]
    );
    let mut toast = toast.max(0);
    assert!(toast.push("Hidden", ToastLevel::Error, None) > ids[5]);
    assert_eq!(toast.messages().count(), 0);
    Ok(())
}

#[test]
fn toast_query() -> Result<(), InvokeError> {
    let mut toast = Toast::new();
    let first = toast.push("Saved résumé", ToastLevel::Success, None);
    let second = toast.push("Working", ToastLevel::Info, None);
    let third = toast.push("Résumé changed", ToastLevel::Warning, None);
    let toast = Mounted::new(toast);
    assert_eq!(
        toast.ui.query(toast.control.id(), &Query::default())?,
        Some(Page {
            items: vec![
                json!(format!("{third} warning: Résumé changed")),
                json!(format!("{second} info: Working")),
                json!(format!("{first} success: Saved résumé")),
            ],
            total: 3,
            next: None,
        })
    );
    let query = Query {
        text: Some("RÉSUMÉ".into()),
        from: 0,
        limit: 1,
    };
    assert_eq!(
        toast.ui.query(toast.control.id(), &query)?,
        Some(Page {
            items: vec![json!(format!("{third} warning: Résumé changed"))],
            total: 2,
            next: Some(1),
        })
    );
    assert_eq!(
        toast
            .ui
            .query(toast.control.id(), &Query { from: 1, ..query })?,
        Some(Page {
            items: vec![json!(format!("{first} success: Saved résumé"))],
            total: 2,
            next: None,
        })
    );
    Ok(())
}

#[cfg(feature = "agent")]
#[test]
fn toast_agent() -> Result<(), Box<dyn std::error::Error>> {
    let mut toast = Toast::new();
    toast.push("Working", ToastLevel::Info, None);
    let newest = toast.push("Saved", ToastLevel::Success, None);
    let toast = Mounted::new(toast);
    let agent = toast.ui.agent();
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 1\n@1 control =\"success: Saved\" n=2 !dismiss(id:int) !dismiss_all ?query"
    );
    assert_eq!(
        agent.handle("query @1 saved"),
        format!("\"{newest} success: Saved\"\ntotal 1")
    );
    assert!(matches!(
        agent.act("@1 dismiss 999"),
        Err(rust_use::ActError::Step {
            source: InvokeError::Action(ActionError::Rejected(reason)),
            ..
        }) if reason == "no message 999"
    ));
    agent.act(format!("@1 dismiss {newest}"))?;
    assert_eq!(
        agent.snapshot().to_string(),
        "rev 3\n@1 control =\"info: Working\" n=1 !dismiss(id:int) !dismiss_all ?query"
    );
    agent.act("@1 dismiss_all")?;
    assert_eq!(agent.snapshot().to_string(), "rev 4\n@1 control ?query");
    for command in ["dismiss 1", "dismiss_all"] {
        assert!(matches!(
            agent.act(format!("@1 {command}")),
            Err(rust_use::ActError::Step {
                source: InvokeError::Action(ActionError::Disabled(_)),
                ..
            })
        ));
    }
    Ok(())
}

#[test]
fn drag_drop() -> Result<(), InvokeError> {
    let calls = Arc::new(AtomicUsize::new(0));
    let called = calls.clone();
    let mut drag = DragDrop::default().on_drop(move |from: u8, to: u8| {
        assert_eq!((from, to), (1, 2));
        called.fetch_add(1, Ordering::Relaxed);
        Ok(())
    });
    drag.start(7);
    let board = Mounted::new(drag);
    board.act("drop", (1, 2))?;
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    board.check(Describe::new().attr("drag", 7), &["drop"])
}
