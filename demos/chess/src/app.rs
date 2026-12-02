//! Registry and server lifetime for a single chess window.
use crate::{
    Board, Metrics, a11y,
    match_state::{self, Match},
};
use rust_use::prelude::*;

/// One shared game and its automation endpoint.
pub struct ChessApp {
    /// Registry observed by the window and native agent.
    pub ui: Ui,
    /// The board exposed to agents.
    pub board: Handle<Board>,
    /// Match presentation and clocks controlled by the referee.
    pub match_state: Handle<Match>,
    /// Request counters for both interfaces.
    pub metrics: Metrics,
    server: Option<ServerGuard>,
}

impl Default for ChessApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ChessApp {
    /// Create a game in the standard starting position.
    pub fn new() -> Self {
        let ui = Ui::new();
        ui.record_history(&History::new()).detach();
        let board = ui.mount(Board::default()).label("Chess board");
        let match_state = ui.mount(Match::default()).label("Match");
        Self {
            ui,
            board,
            match_state,
            metrics: Metrics::default(),
            server: None,
        }
    }

    /// Serve native, baseline, and referee commands on a named local socket.
    ///
    /// # Errors
    /// Returns an error for an invalid name or failure to start the listener.
    pub fn serve(&mut self, name: &str) -> Result<(), IpcError> {
        let board = self.board.clone();
        let metrics = self.metrics.clone();
        let controls = metrics.clone();
        let match_state = self.match_state.clone();
        self.server = Some(
            Server::new(&self.ui)
                .endpoint(Endpoint::new(name)?)
                .command("a11y", move |args| a11y::handle(&board, args))
                .command("metrics", move |args| {
                    match args {
                        "" => (),
                        "reset" => controls.reset(),
                        _ => return "err expected metrics [reset]".into(),
                    }
                    serde_json::json!(controls.snapshot()).to_string()
                })
                .command("referee", move |args| {
                    match_state::handle(&match_state, args)
                })
                .observe(move |log| metrics.observe(log))
                .spawn()?,
        );
        Ok(())
    }
}
