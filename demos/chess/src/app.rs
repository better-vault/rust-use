//! Registry and server lifetime for a single chess window.
use crate::{
    Board, Metrics, a11y,
    match_state::{self, Match},
};
use rust_use::prelude::*;

const REFEREE_TOKEN_REQUIRED: &str = "err referee commands need the referee's token";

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

    /// Serve native and baseline commands on a named local socket.
    /// Referee commands require the token configured by `RUST_USE_REFEREE_TOKEN`.
    ///
    /// # Errors
    /// Returns an error for an invalid name or failure to start the listener.
    pub fn serve(&mut self, name: &str) -> Result<(), IpcError> {
        let board = self.board.clone();
        let metrics = self.metrics.clone();
        let controls = metrics.clone();
        let match_state = self.match_state.clone();
        let match_board = board.clone();
        let referee_token = std::env::var("RUST_USE_REFEREE_TOKEN")
            .ok()
            .filter(|token| !token.is_empty());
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
                    handle_referee(&match_state, &match_board, referee_token.as_deref(), args)
                })
                .observe(move |log| metrics.observe(log))
                .spawn()?,
        );
        Ok(())
    }
}

fn handle_referee(
    state: &Handle<Match>,
    board: &Handle<Board>,
    token: Option<&str>,
    args: &str,
) -> String {
    match args.split_once(char::is_whitespace) {
        Some((provided, command)) if token == Some(provided) => {
            match_state::handle(state, board, command)
        }
        _ => REFEREE_TOKEN_REQUIRED.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referee_requires_the_configured_token_for_reads_and_writes() {
        let app = ChessApp::new();
        let handle = |args| handle_referee(&app.match_state, &app.board, Some("match-key"), args);
        for args in [
            "",
            "clock 60000 70000",
            "wrong-key clock 60000 70000",
            "moves",
            "wrong-key state",
        ] {
            assert_eq!(handle(args), REFEREE_TOKEN_REQUIRED);
        }
        assert_eq!(app.match_state.read(|m| m.clock_white_ms), Some(0));
        assert_eq!(handle("match-key clock 60000 70000"), "ok");
        assert_eq!(app.match_state.read(|m| m.clock_white_ms), Some(60_000));
        assert_eq!(handle("match-key moves"), "");
    }

    #[test]
    fn referee_is_disabled_without_a_configured_token() {
        let app = ChessApp::new();
        let reply = handle_referee(
            &app.match_state,
            &app.board,
            None,
            "match-key clock 60000 70000",
        );
        assert_eq!(reply, REFEREE_TOKEN_REQUIRED);
        assert_eq!(app.match_state.read(|m| m.clock_white_ms), Some(0));
    }
}
