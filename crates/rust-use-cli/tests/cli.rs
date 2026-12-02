//! Drive a live app through independent CLI processes.
use rust_use_agent::ipc::{Endpoint, Server};
use rust_use_core::{
    ActionError, ActionSpec, Args, Behavior, ChangeSource, Describe, History, Primitive, Ui, Value,
};
use std::{fs, process::Command, sync::mpsc, thread, time::Duration};

#[derive(Clone)]
struct Button(bool);
impl Primitive for Button {
    const NAME: &'static str = "button";

    fn checkpoint(&self) -> Option<Box<dyn std::any::Any + Send>> {
        Some(Box::new(self.clone()))
    }

    fn restore(&mut self, saved: Box<dyn std::any::Any + Send>) {
        if let Ok(saved) = saved.downcast::<Self>() {
            *self = *saved;
        }
    }
}
impl Behavior for Button {
    fn describe(&self, d: &mut Describe) {
        d.value(self.0);
    }
    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec::new("press", "Press.", &[])]
    }
    fn invoke(&mut self, name: &str, _: &Args) -> Option<Result<Value, ActionError>> {
        (name == "press").then(|| {
            self.0 = true;
            Ok(Value::Null)
        })
    }
}

#[test]
fn cli_session() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = Endpoint::new(&format!("cli-{}", std::process::id()))?;
    let ui = Ui::new();
    ui.mount(Button(false));
    let guard = Server::new(&ui)
        .endpoint(endpoint.clone())
        .command("echo", str::to_owned)
        .spawn()?;
    let run = |args: &[&str], code| -> Result<String, Box<dyn std::error::Error>> {
        let out = Command::new(env!("CARGO_BIN_EXE_rust-use"))
            .args(["--app", endpoint.name()])
            .args(args)
            .output()?;
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if code == 2 {
            assert!(out.stdout.is_empty());
            return Ok(String::from_utf8(out.stderr)?);
        }
        assert!(out.stderr.is_empty());
        Ok(String::from_utf8(out.stdout)?)
    };
    assert_eq!(run(&["snapshot"], 0)?, "rev 1\n@1 button =false !press");
    assert_eq!(
        run(&["act", "@1", "press"], 0)?,
        "ok\nrev 2\n@1 button =true !press"
    );
    ui.mount(Button(false));
    assert_eq!(run(&["diff"], 0)?, "rev 3\n@2 button =false !press");
    assert_eq!(run(&["diff"], 0)?, "rev 3");
    assert_eq!(
        run(&["snapshot", "--from", "@1", "--limit", "1"], 0)?,
        "rev 3\n@1 button =true !press\nmore 1 from=@2"
    );
    assert_eq!(
        run(&["query", "--kind", "button", "FALSE", "--from", "@1"], 0)?,
        "rev 3\n@2 button =false !press"
    );
    assert_eq!(
        run(&["query", "--text", "button", "--limit", "1"], 0)?,
        "rev 3\n@1 button =true !press\nmore 1 from=@2"
    );
    assert_eq!(run(&["query", "@1"], 0)?, "not queryable");
    assert_eq!(run(&["raw", "echo", "two", "words"], 0)?, "two words");
    assert!(run(&["act", "@1", "missing"], 1)?.starts_with("err 1"));
    drop(guard);

    let path = endpoint.revision_path();
    assert_eq!(
        fs::read_to_string(&path)?,
        format!("{:016x}:3", ui.session())
    );
    let replacement = Ui::new();
    replacement.mount(Button(true)).label("Replacement");
    replacement.mount(Button(true));
    assert_eq!(replacement.revision(), ui.revision());
    let (tx, rx) = mpsc::channel();
    let guard = Server::new(&replacement)
        .endpoint(endpoint.clone())
        .observe(move |log| {
            let _ = tx.send((log.request.to_owned(), log.connection));
        })
        .spawn()?;

    let reset = "# app restarted; showing everything\nrev 3\n@1 button \"Replacement\" =true !press\n@2 button =true !press";
    assert_eq!(run(&["diff"], 0)?, reset);
    let (request, connection) = rx.recv_timeout(Duration::from_secs(1))?;
    assert_eq!(request, "hello");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1))?,
        ("diff 0".into(), connection)
    );
    let saved = format!("{:016x}:3", replacement.session());
    assert_eq!(fs::read_to_string(&path)?, saved);
    assert_eq!(run(&["diff"], 0)?, "rev 3");
    fs::write(&path, format!("{:016x}:4", replacement.session()))?;
    assert_eq!(run(&["diff"], 0)?, reset);
    fs::write(&path, "3")?;
    assert_eq!(run(&["wait", "--timeout", "2000"], 0)?, reset);
    assert_eq!(fs::read_to_string(&path)?, saved);

    drop(guard);
    let diagnostic = run(&["snapshot"], 2)?;
    assert_eq!(diagnostic.lines().count(), 1);
    assert!(diagnostic.contains("ipc"));
    fs::remove_file(&path)?;
    fs::remove_file(path.with_extension("rev.lock"))?;
    Ok(())
}

#[test]
fn cli_wait_returns_and_saves_the_next_change() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = Endpoint::new(&format!("cli-{}-wait", std::process::id()))?;
    let ui = Ui::new();
    let button = ui.mount(Button(false));
    let (hello, requested) = mpsc::channel();
    let _server = Server::new(&ui)
        .endpoint(endpoint.clone())
        .observe(move |log| {
            if log.request == "hello" {
                let _ = hello.send(());
            }
        })
        .spawn()?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rust-use"))
            .args(["--app", endpoint.name()])
            .args(args)
            .output()
    };
    assert!(run(&["snapshot"])?.status.success());
    requested.recv_timeout(Duration::from_secs(1))?;
    let actor = thread::spawn(move || {
        assert!(requested.recv_timeout(Duration::from_secs(2)).is_ok());
        thread::sleep(Duration::from_millis(25));
        assert!(button.invoke("press", (), ChangeSource::User).is_ok());
    });

    let reply = run(&["wait", "--timeout", "2000"])?;
    assert!(actor.join().is_ok());
    assert!(
        reply.status.success(),
        "{}",
        String::from_utf8_lossy(&reply.stderr)
    );
    assert_eq!(reply.stdout, b"rev 2\n@1 button =true !press");
    let path = endpoint.revision_path();
    assert_eq!(
        fs::read_to_string(&path)?,
        format!("{:016x}:2", ui.session())
    );
    assert_eq!(run(&["diff"])?.stdout, b"rev 2");
    fs::remove_file(path.with_extension("rev.lock"))?;
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn cli_undo_updates_the_saved_cursor() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = Endpoint::new(&format!("cli-{}-undo", std::process::id()))?;
    let ui = Ui::new();
    ui.mount(Button(false));
    let history = History::new();
    let _registration = ui.record_history(&history);
    let _server = Server::new(&ui).endpoint(endpoint.clone()).spawn()?;
    let run = |args: &[&str], code| -> Result<String, Box<dyn std::error::Error>> {
        let out = Command::new(env!("CARGO_BIN_EXE_rust-use"))
            .args(["--app", endpoint.name()])
            .args(args)
            .output()?;
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    };
    assert_eq!(
        run(&["act", "button", "press"], 0)?,
        "ok\nrev 2\n@1 button =true !press"
    );
    assert_eq!(
        run(&["undo"], 0)?,
        "ok\nundone 1 components\nrev 3\n@1 button =false !press"
    );
    assert_eq!(run(&["undo"], 1)?, "err undo: nothing to undo");
    assert_eq!(run(&["diff"], 0)?, "rev 3");
    let path = endpoint.revision_path();
    fs::remove_file(path.with_extension("rev.lock"))?;
    fs::remove_file(path)?;
    Ok(())
}
