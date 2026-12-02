//! Local socket transport integration tests.
#![cfg(feature = "ipc")]

use rust_use_agent::{
    UiAgentExt,
    ipc::{Client, Endpoint, IpcError, Server},
};
use rust_use_core::{
    ActionError, ActionSpec, Args, Behavior, Describe, History, Primitive, Ui, Value,
};
use std::{
    io::{Read, Write},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Counter(u32);
impl Primitive for Counter {
    const NAME: &'static str = "counter";

    fn checkpoint(&self) -> Option<Box<dyn std::any::Any + Send>> {
        Some(Box::new(self.clone()))
    }

    fn restore(&mut self, saved: Box<dyn std::any::Any + Send>) {
        if let Ok(saved) = saved.downcast::<Self>() {
            *self = *saved;
        }
    }
}
impl Behavior for Counter {
    fn describe(&self, d: &mut Describe) {
        d.value(self.0);
    }
    fn actions(&self) -> Vec<ActionSpec> {
        vec![
            ActionSpec::new("inc", "Increment.", &[]),
            ActionSpec::new("confirmed_inc", "Increment with approval.", &[])
                .confirm("Increment the counter"),
        ]
    }
    fn invoke(&mut self, action: &str, _: &Args) -> Option<Result<Value, ActionError>> {
        if !matches!(action, "inc" | "confirmed_inc") {
            return None;
        }
        self.0 += 1;
        Some(Ok(self.0.into()))
    }
}

struct Title;
impl Primitive for Title {
    const NAME: &'static str = "title";
}
impl Behavior for Title {
    fn describe(&self, d: &mut Describe) {
        d.value("Démo");
    }
}

fn screen() -> Ui {
    let ui = Ui::new();
    ui.mount(Counter(0));
    ui.mount(Title);
    ui
}

fn endpoint(test: &str) -> Result<Endpoint, IpcError> {
    Endpoint::new(&format!("ipc-{}-{test}", std::process::id()))
}

#[test]
fn round_trip_and_independent_sessions() -> Result<(), IpcError> {
    let guard = Server::new(&screen())
        .endpoint(endpoint("sessions")?)
        .spawn()?;
    let mut first = Client::connect(guard.endpoint())?;
    let mut second = Client::connect(guard.endpoint())?;
    let reference = screen();
    let a = reference.agent();
    let b = reference.agent();
    for command in ["snapshot", "snapshot --verbose", "query title", "unknown"] {
        assert_eq!(first.request(command)?, a.handle(command));
    }
    assert_eq!(second.request("snapshot")?, b.handle("snapshot"));
    for command in ["act counter inc", "diff"] {
        assert_eq!(first.request(command)?, a.handle(command));
    }
    assert_eq!(second.request("diff")?, b.handle("diff"));
    Ok(())
}

#[test]
fn wait_allows_other_connections_to_snapshot_and_act() -> Result<(), Box<dyn std::error::Error>> {
    let ui = screen();
    let server = Server::new(&ui).endpoint(endpoint("wait")?).spawn()?;
    let mut waiter = Client::connect(server.endpoint())?;
    let snapshot = waiter.request("snapshot")?;
    let (ready, started) = mpsc::channel();
    let (result, reply) = mpsc::channel();
    let worker = thread::spawn(move || {
        assert!(ready.send(()).is_ok());
        assert!(result.send(waiter.request("wait --timeout 2000")).is_ok());
    });

    started.recv_timeout(Duration::from_secs(1))?;
    assert!(matches!(
        reply.recv_timeout(Duration::from_millis(20)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let mut reader = Client::connect(server.endpoint())?;
    assert_eq!(reader.request("snapshot")?, snapshot);
    assert!(matches!(reply.try_recv(), Err(mpsc::TryRecvError::Empty)));

    let mut actor = Client::connect(server.endpoint())?;
    assert!(actor.request("act counter inc")?.starts_with("ok\n"));
    assert_eq!(
        reply.recv_timeout(Duration::from_secs(1))??,
        "rev 3\n@1 counter =1 !inc !!confirmed_inc"
    );
    assert!(worker.join().is_ok());
    Ok(())
}

#[test]
fn policy_commands_observation() -> Result<(), Box<dyn std::error::Error>> {
    let ui = screen();
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = Server::new(&ui)
        .endpoint(endpoint("custom")?)
        .command("echo", str::to_owned)
        .allow(|_| false)
        .observe(move |r| {
            let _ = tx.send((r.request.to_owned(), r.reply.to_owned(), r.connection));
        })
        .spawn()?;
    let mut client = Client::connect(guard.endpoint())?;
    assert_eq!(client.request("echo two\nlines")?, "two\nlines");
    let denial = client.request("act counter inc")?;
    assert!(denial.contains("denied"), "{denial}");
    let first = rx.recv_timeout(Duration::from_secs(1))?;
    let second = rx.recv_timeout(Duration::from_secs(1))?;
    assert_eq!(
        first,
        ("echo two\nlines".into(), "two\nlines".into(), second.2)
    );
    assert_eq!(second.1, denial);
    drop(guard);
    assert!(client.request("act counter inc").is_err());
    assert!(ui.agent().handle("act counter inc").starts_with("ok"));
    Ok(())
}

#[cfg(unix)]
fn path(endpoint: &Endpoint) -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map_or_else(
            || {
                std::env::temp_dir()
                    .join(format!("rust-use-{}", rustix::process::geteuid().as_raw()))
            },
            |p| std::path::PathBuf::from(p).join("rust-use"),
        )
        .join(format!("{}.sock", endpoint.name()))
}

#[test]
fn oversized_frame() -> Result<(), IpcError> {
    use interprocess::local_socket::{Stream, prelude::*};
    let guard = Server::new(&screen())
        .endpoint(endpoint("oversize")?)
        .spawn()?;
    #[cfg(unix)]
    let address =
        path(guard.endpoint()).to_fs_name::<interprocess::local_socket::GenericFilePath>()?;
    #[cfg(windows)]
    let address = format!("rust-use-{}", guard.endpoint().name())
        .to_ns_name::<interprocess::local_socket::GenericNamespaced>()?;
    let mut raw = Stream::connect(address)?;
    raw.write_all(&((16_u32 << 20) + 1).to_le_bytes())?;
    let mut header = [0; 4];
    raw.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    assert!(len < 100);
    let mut reply = vec![0; len];
    raw.read_exact(&mut reply)?;
    assert!(reply.starts_with(b"err frame too large"));
    assert_eq!(raw.read(&mut header)?, 0);
    assert!(
        Client::connect(guard.endpoint())?
            .request("snapshot")?
            .starts_with("rev")
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn cleanup_and_stale_recovery() -> Result<(), IpcError> {
    let ui = screen();
    let name = endpoint("cleanup")?;
    let start = || Server::new(&ui).endpoint(name.clone()).spawn();
    let guard = start()?;
    assert!(start().is_err());
    assert!(rust_use_agent::ipc::list_endpoints().contains(&name));
    drop(guard);
    assert!(!path(&name).exists());
    drop(std::os::unix::net::UnixListener::bind(path(&name))?);
    let guard = start()?;
    assert_eq!(
        Client::connect(&name)?.request("snapshot")?,
        ui.agent().handle("snapshot")
    );
    drop(guard);
    assert!(!path(&name).exists());
    Ok(())
}

#[test]
fn latency_smoke() -> Result<(), IpcError> {
    let ui = Ui::new();
    for n in 0..20 {
        ui.mount(Counter(n));
    }
    let guard = Server::new(&ui).endpoint(endpoint("latency")?).spawn()?;
    let mut client = Client::connect(guard.endpoint())?;
    let expected = ui.agent().handle("snapshot");
    let start = Instant::now();
    for _ in 0..1000 {
        assert_eq!(client.request("snapshot")?, expected);
    }
    let elapsed = start.elapsed();
    eprintln!("Mean snapshot round trip: {:?}", elapsed / 1000);
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    Ok(())
}

#[test]
fn fresh_connection_latency() -> Result<(), IpcError> {
    const ITERATIONS: u32 = 200;
    let ui = screen();
    let guard = Server::new(&ui).endpoint(endpoint("fresh")?).spawn()?;
    let expected = ui.agent().handle("snapshot");

    let start = Instant::now();
    for _ in 0..ITERATIONS {
        let mut client = Client::connect(guard.endpoint())?;
        assert_eq!(client.request("snapshot")?, expected);
    }
    let mean = start.elapsed() / ITERATIONS;
    eprintln!("Mean connect + snapshot + disconnect: {mean:?}");
    assert!(mean < Duration::from_millis(2), "{mean:?}");
    Ok(())
}

#[test]
fn client_act_waits_for_approval() -> Result<(), Box<dyn std::error::Error>> {
    let ui = screen();
    let approvals = rust_use_core::Approvals::new().timeout(Duration::from_secs(5));
    let _registration = ui.require_approval(&approvals);
    let (tx, rx) = std::sync::mpsc::channel();
    let _listener = approvals.on_request(move |r| {
        let _ = tx.send(r.id);
    });
    let server = Server::new(&ui).endpoint(endpoint("approval")?).spawn()?;
    let mut client = Client::connect(server.endpoint())?;
    let worker = std::thread::spawn(move || client.request("act counter confirmed_inc"));
    let id = rx.recv_timeout(Duration::from_secs(3))?;
    assert!(!worker.is_finished());
    assert_eq!(ui.component("counter")?.describe.primary(), Some(&0.into()));
    assert!(approvals.approve(id));
    let reply = worker.join().map_err(|_| "client thread panicked")??;
    assert!(reply.starts_with("ok\n=> 1 1"), "{reply}");
    Ok(())
}

#[test]
fn undo_across_ipc_connections() -> Result<(), IpcError> {
    let ui = screen();
    let history = History::new();
    let _registration = ui.record_history(&history);
    let server = Server::new(&ui).endpoint(endpoint("undo")?).spawn()?;
    let mut actor = Client::connect(server.endpoint())?;
    assert!(
        actor
            .request("act counter inc; counter inc")?
            .starts_with("ok")
    );
    drop(actor);
    let mut client = Client::connect(server.endpoint())?;
    assert_eq!(
        client.request("undo")?,
        "ok\nundone 1 components\nrev 5\n@1 counter =0 !inc !!confirmed_inc"
    );
    assert_eq!(client.request("diff")?, "rev 5");
    assert_eq!(client.request("undo")?, "err undo: nothing to undo");
    Ok(())
}
