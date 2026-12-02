//! Hidden match presentation and chess clocks controlled through the referee IPC command.
use crate::Board;
use rust_use::prelude::*;
use std::time::Instant;
use thiserror::Error;

/// Player names, clocks, and referee messages for the match card.
#[derive(Primitive, Default)]
#[primitive(name = "match", hidden, no_actions)]
pub struct Match {
    /// White player's display name.
    #[agent(skip)]
    pub white: Option<String>,
    /// Black player's display name.
    #[agent(skip)]
    pub black: Option<String>,
    /// White's remaining milliseconds before subtracting the current turn's elapsed time.
    #[agent(skip)]
    pub clock_white_ms: u64,
    /// Black's remaining milliseconds before subtracting the current turn's elapsed time.
    #[agent(skip)]
    pub clock_black_ms: u64,
    /// The side whose clock is running, `w` or `b`.
    #[agent(skip)]
    pub running: Option<char>,
    /// Start of the current clock interval.
    #[agent(skip)]
    pub running_since: Option<Instant>,
    #[agent(skip)]
    countdown: Option<Countdown>,
    /// White's cumulative token count.
    #[agent(skip)]
    pub tokens_white: u64,
    /// Black's cumulative token count.
    #[agent(skip)]
    pub tokens_black: u64,
    /// Final score and reason supplied by the referee.
    #[agent(skip)]
    pub result: Option<String>,
    /// Latest status message supplied by the referee.
    #[agent(skip)]
    pub status: Option<String>,
}

#[derive(Clone, Copy)]
struct Countdown {
    duration_ms: u64,
    target_ms: u64,
}

impl Match {
    /// Read the live remaining milliseconds for White and Black at the same instant.
    pub fn remaining(&self, now: Instant) -> (u64, u64) {
        let elapsed = self.running_since.map_or(0, |since| {
            u64::try_from(now.saturating_duration_since(since).as_millis()).unwrap_or(u64::MAX)
        });
        let remaining = |clock: u64| {
            let Some(countdown) = self.countdown else {
                return clock.saturating_sub(elapsed);
            };
            let elapsed = elapsed.min(countdown.duration_ms);
            let spent = clock.saturating_sub(countdown.target_ms);
            let scaled =
                u128::from(spent) * u128::from(elapsed) / u128::from(countdown.duration_ms);
            clock.saturating_sub(u64::try_from(scaled).unwrap_or(u64::MAX))
        };
        let (white, black) = (self.clock_white_ms, self.clock_black_ms);
        match self.running {
            Some('w') => (remaining(white), black),
            Some('b') => (white, remaining(black)),
            _ => (white, black),
        }
    }

    fn start(&mut self, side: char, now: Instant, countdown: Option<Countdown>) {
        self.stop(now);
        self.running = Some(side);
        self.running_since = Some(now);
        self.countdown = countdown;
    }

    fn stop(&mut self, now: Instant) {
        (self.clock_white_ms, self.clock_black_ms) = self.remaining(now);
        self.running = None;
        self.running_since = None;
        self.countdown = None;
    }
}

#[derive(Debug, Error)]
enum RefereeError {
    #[error("expected referee {0}")]
    Usage(&'static str),
    #[error(
        "expected a referee command (players, clock, start, stop, tokens, status, result, state, or moves)"
    )]
    UnknownCommand,
    #[error("referee requests must be a single line")]
    Multiline,
    #[error("match unavailable")]
    Unavailable,
    #[error("board unavailable")]
    BoardUnavailable,
}

pub(crate) fn handle(state: &Handle<Match>, board: &Handle<Board>, request: &str) -> String {
    request_reply(state, board, request).unwrap_or_else(|err| format!("err {err}"))
}

fn request_reply(
    state: &Handle<Match>,
    board: &Handle<Board>,
    request: &str,
) -> Result<String, RefereeError> {
    let request = request.trim();
    if request.contains(['\n', '\r']) {
        return Err(RefereeError::Multiline);
    }
    let (command, args) = request
        .split_once(char::is_whitespace)
        .unwrap_or((request, ""));
    let args = args.trim();
    match command {
        "players" => {
            let (white, black) = args
                .split_once(" | ")
                .filter(|&(_, black)| !black.contains(" | "))
                .map(|(white, black)| (white.trim(), black.trim()))
                .filter(|(white, black)| !white.is_empty() && !black.is_empty())
                .ok_or(RefereeError::Usage("players <white name> | <black name>"))?;
            update(state, |m| {
                m.white = Some(white.to_owned());
                m.black = Some(black.to_owned());
            })
        }
        "clock" => {
            let (white, black) =
                number_pair(args).ok_or(RefereeError::Usage("clock <white_ms> <black_ms>"))?;
            update(state, |m| {
                m.clock_white_ms = white;
                m.clock_black_ms = black;
                m.running = None;
                m.running_since = None;
                m.countdown = None;
            })
        }
        "start" => {
            const USAGE: &str = "start w|b [<duration_ms> <target_ms>]";
            let (side, countdown) =
                if let Some((side, timing)) = args.split_once(char::is_whitespace) {
                    let (duration_ms, target_ms) = number_pair(timing.trim_start())
                        .filter(|&(duration_ms, _)| duration_ms > 0)
                        .ok_or(RefereeError::Usage(USAGE))?;
                    (
                        side,
                        Some(Countdown {
                            duration_ms,
                            target_ms,
                        }),
                    )
                } else {
                    (args, None)
                };
            let side = match side {
                "w" => 'w',
                "b" => 'b',
                _ => return Err(RefereeError::Usage(USAGE)),
            };
            update(state, |m| m.start(side, Instant::now(), countdown))
        }
        "stop" if args.is_empty() => update(state, |m| m.stop(Instant::now())),
        "stop" => Err(RefereeError::Usage("stop")),
        "tokens" => {
            let (white, black) =
                number_pair(args).ok_or(RefereeError::Usage("tokens <white> <black>"))?;
            update(state, |m| (m.tokens_white, m.tokens_black) = (white, black))
        }
        "status" => update(state, |m| {
            m.status = (!args.is_empty()).then(|| args.to_owned());
        }),
        "result" if !args.is_empty() => update(state, |m| {
            m.stop(Instant::now());
            m.result = Some(args.to_owned());
        }),
        "result" => Err(RefereeError::Usage("result <text>")),
        "state" if args.is_empty() => state
            .read(|m| {
                let (white_ms, black_ms) = m.remaining(Instant::now());
                serde_json::json!({
                    "white_ms": white_ms,
                    "black_ms": black_ms,
                    "running": m.running,
                    "result": m.result,
                })
                .to_string()
            })
            .ok_or(RefereeError::Unavailable),
        "state" => Err(RefereeError::Usage("state")),
        "moves" if args.is_empty() => board
            .read(|b| b.history_san().join("\n"))
            .ok_or(RefereeError::BoardUnavailable),
        "moves" => Err(RefereeError::Usage("moves")),
        _ => Err(RefereeError::UnknownCommand),
    }
}

fn number_pair(args: &str) -> Option<(u64, u64)> {
    let (white, black) = args.split_once(char::is_whitespace)?;
    Some((white.parse().ok()?, black.trim_start().parse().ok()?))
}

fn update(state: &Handle<Match>, f: impl FnOnce(&mut Match)) -> Result<String, RefereeError> {
    state
        .update(ChangeSource::Program, f)
        .ok_or(RefereeError::Unavailable)?;
    Ok("ok".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChessApp;
    use serde_json::{Value, json};
    use std::time::Duration;

    #[test]
    fn clocks_fold_elapsed_time_when_switching_or_stopping() {
        let mut state = Match {
            clock_white_ms: 1_000,
            clock_black_ms: 2_000,
            ..Match::default()
        };
        let begin = Instant::now();
        let at = |ms| begin + Duration::from_millis(ms);
        state.start('w', begin, None);
        assert_eq!(state.remaining(at(250)), (750, 2_000));
        assert_eq!(state.clock_white_ms, 1_000);

        state.start('b', at(500), None);
        assert_eq!(state.clock_white_ms, 500);
        assert_eq!(state.remaining(at(900)), (500, 1_600));

        state.start('b', at(1_000), None);
        assert_eq!(state.clock_black_ms, 1_500);
        assert_eq!(state.remaining(at(3_000)), (500, 0));
        state.stop(at(3_000));
        assert_eq!(state.remaining(at(4_000)), (500, 0));
        assert_eq!(state.running, None);
        assert_eq!(state.running_since, None);
        state.stop(at(4_000));
        assert_eq!(state.remaining(at(5_000)), (500, 0));
    }

    #[test]
    fn timed_start_counts_down_to_the_target_and_holds_there() {
        let app = ChessApp::new();
        let state = &app.match_state;
        let command = |request| handle(state, &app.board, request);
        assert_eq!(command("clock 30000 7000"), "ok");
        assert_eq!(command("start b 500 0"), "ok");
        assert_eq!(
            state.read(|m| m.running_since.map(|start| {
                [0, 250, 500, 800].map(|ms| m.remaining(start + Duration::from_millis(ms)))
            })),
            Some(Some([
                (30_000, 7_000),
                (30_000, 3_500),
                (30_000, 0),
                (30_000, 0)
            ]))
        );
        assert_eq!(command("clock 30000 7000"), "ok");
        assert_eq!(command("start b"), "ok");
        assert_eq!(
            state.read(|m| m
                .running_since
                .map(|start| { m.remaining(start + Duration::from_millis(250)) })),
            Some(Some((30_000, 6_750)))
        );
    }

    #[test]
    fn referee_commands_update_the_match_and_report_live_state() -> Result<(), serde_json::Error> {
        let app = ChessApp::new();
        let state = &app.match_state;
        let command = |request| handle(state, &app.board, request);
        let status = || serde_json::from_str::<Value>(&command("state"));
        assert_eq!(command("players Claude Opus 5.5 | GPT-6.2 Sol"), "ok");
        assert_eq!(
            state.read(|m| (m.white.clone(), m.black.clone())),
            Some((Some("Claude Opus 5.5".into()), Some("GPT-6.2 Sol".into())))
        );
        assert_eq!(command("clock 1 60000"), "ok");
        assert_eq!(command("start w"), "ok");
        state.update(ChangeSource::Program, |m| {
            m.running_since = Instant::now().checked_sub(Duration::from_secs(1));
        });
        assert_eq!(
            status()?,
            json!({"white_ms": 0, "black_ms": 60000,
            "running": "w", "result": null})
        );
        assert_eq!(command("stop"), "ok");
        assert_eq!(
            status()?,
            json!({"white_ms": 0, "black_ms": 60000,
            "running": null, "result": null})
        );

        assert_eq!(command("start b"), "ok");
        assert_eq!(status()?["running"], "b");
        assert_eq!(command("clock 30000 0"), "ok");
        assert_eq!(
            status()?,
            json!({"white_ms": 30000, "black_ms": 0,
            "running": null, "result": null})
        );
        assert_eq!(command("tokens 210 340"), "ok");
        assert_eq!(
            state.read(|m| (m.tokens_white, m.tokens_black)),
            Some((210, 340))
        );
        assert_eq!(command("status Sol 6.2 is thinking…"), "ok");
        assert_eq!(
            state.read(|m| m.status.clone()),
            Some(Some("Sol 6.2 is thinking…".into()))
        );
        assert_eq!(command("status"), "ok");
        assert_eq!(state.read(|m| m.status.clone()), Some(None));

        assert_eq!(command("start b"), "ok");
        assert_eq!(command("result 1-0 Black lost on time"), "ok");
        assert_eq!(
            status()?,
            json!({"white_ms": 30000, "black_ms": 0,
            "running": null, "result": "1-0 Black lost on time"})
        );
        Ok(())
    }

    #[test]
    fn invalid_referee_commands_return_errors_without_mutating_state() {
        let ui = Ui::new();
        let state = ui.mount(Match::default());
        let board = ui.mount(Board::default());
        let before = ui.agent().snapshot().revision;
        for request in [
            "",
            "unknown",
            "players White|Black",
            "players White | ",
            "players | Black",
            "players A | B | C",
            "clock 100",
            "clock -1 2",
            "clock 1 2 3",
            "clock 1 18446744073709551616",
            "start",
            "start white",
            "start w b",
            "start b 0 10",
            "start b 500",
            "stop now",
            "tokens many 2",
            "tokens 1",
            "tokens 1 2 3",
            "result",
            "state now",
            "moves now",
            "status thinking\nstop",
        ] {
            let reply = handle(&state, &board, request);
            assert!(reply.starts_with("err "), "{request:?}: {reply}");
        }
        assert_eq!(ui.agent().snapshot().revision, before);
    }

    #[test]
    fn match_is_hidden_while_board_moves_still_work() -> Result<(), Box<dyn std::error::Error>> {
        let app = ChessApp::new();
        let agent = app.ui.agent();
        let before = agent.snapshot();
        let command = |request| handle(&app.match_state, &app.board, request);
        assert_eq!(command("players Claude | Sol"), "ok");
        assert_eq!(command("status Thinking…"), "ok");
        assert_eq!(command("moves"), "");
        let snapshot = agent.snapshot();
        assert_eq!(snapshot.components.len(), 1);
        assert_eq!(snapshot.components[0].id, app.board.id());
        assert_eq!(
            snapshot.components[0].describe,
            before.components[0].describe
        );
        assert_eq!(snapshot.components[0].actions, before.components[0].actions);
        assert!(app.ui.resolve_for("Match", ChangeSource::Agent).is_err());
        assert!(
            app.ui
                .resolve_for(app.match_state.id(), ChangeSource::Agent)
                .is_err()
        );
        assert_eq!(agent.act("board move e2e4")?.values, [(1, json!("e4"))]);
        agent.act("board move e7e5")?;
        assert_eq!(command("moves"), "e4\ne5");
        agent.act("board undo")?;
        assert_eq!(command("moves"), "e4");
        Ok(())
    }
}
