# Clocked chess match

Run from a macOS desktop session with Python 3.10 or newer and the Rust toolchain. Close any
running chess demo first. Real-player matches need the authenticated Claude Code and Codex CLIs
on `PATH`. The referee builds `chess-demo` and `rust-use-cli` in the debug profile and puts
`target/debug` first on the players' `PATH`.

```sh
# Six plies at most, with a reproducible random move sequence from the starting position.
python3 bench/match/referee.py --fake --seed 17 --minutes 1 --max-moves 3

# Claude Opus 5.5 as White and GPT-6.2 Sol as Black, with a five-second increment.
python3 bench/match/referee.py --minutes 10 --increment 5 --record

# Swap colors for a second game.
python3 bench/match/referee.py --white sol --black opus --minutes 10 --increment 5
```

The player choices for either color are `opus`, `sol`, and `random`. The default time control is
10 minutes per side with zero increment. The default limit is 80 full moves. `--fake` selects
`random` on both sides, so it needs no model accounts. The fake player asks the board for its
legal moves and uses a seeded pseudorandom selection with a short simulated think. Leave the
board controls to the players during the match.

## Fairness

- Model players start from the standard chess position and get the same instructions, with their
  color, opponent and remaining time filled in. Both use the local `rust-use` MCP server to see
  the board and play moves. The prompt requires them to choose their own moves and forbids chess
  engines, chess libraries, files and the internet.
- Disabling Opus's shell removes a way to run engines. Sol's shell runs in a read-only sandbox
  without network access, which blocks downloading engines. Its MCP server runs outside the
  command sandbox and can reach the demo socket. Both clients load only the match MCP configuration.

## Timing and scoring

- Each attempt starts a fresh headless process in an empty working directory.
- The Python referee measures both clocks with monotonic time and sends their values to the demo
  for display. Each turn includes client startup, board verification and any retry. The referee
  stops the player at the deadline. Only an accepted move earns the increment. A move played before
  the deadline still needs the player to finish its turn within the allotted time.
- Referee commands require a fresh per-match token. The demo receives it at launch, and each
  player starts with an environment free of the token.
- The board supplies legality and SAN. The referee checks that exactly one ply was added to
  the accepted history and the turn flipped, rolls back invalid attempts, and gives one retry
  on the same clock. Two failed attempts forfeit the game. The report counts failed attempts,
  including any attempt interrupted by the clock. The board determines which move was played.
- Thinking time is the clock time spent per turn, including retries and any unfinished turn.
  Average and longest think use that same set of turns. Match wall time runs from the first turn
  through the displayed result. Build, app startup and video post-processing are outside it.
- Opus input includes uncached input, cache creation and cache reads. Sol input already includes
  cached tokens, and Sol output includes reasoning tokens. Totals add the reported usage and charges
  across turns, including failed attempts and the unfinished turn. A metric is unavailable when
  no turn reports it. Opus cost comes from its result events. Sol is billed to the ChatGPT plan.

## Output and video

Each match writes `match.json`, `match.pgn` and `report.md` in a timestamped folder under
`bench/match/out/`. Each turn's raw stdout events go to `turns/<ply>-<side>.jsonl`, using
one-based ply numbers and `w` or `b` for the side. The file includes any retry and any output
captured before a timeout. The referee deletes each attempt's session directory as soon as the
attempt ends. `match.json` lists the calls per turn and `report.md` shows tool counts and any shell
commands for each side.

`--record` needs Swift, FFmpeg with H.264 encoding, and Screen Recording permission for the
terminal. The chess window stays on top while playing and for three captures after the result.
Screenshots are taken every two seconds. The referee uses `caffeinate` to keep the display
awake during recording, skips failed captures, and warns once if ten attempts in a row fail.
The summary reports the number of failed frames. With at least two frames, the referee
assembles `match.mp4` and `match.gif`, each about 75 seconds long with a four-second
final-frame hold. It deletes the source frames even if assembly fails or is skipped.

Replay a saved game with the recorded names, moves, clocks, and token counts.

```sh
python3 bench/match/referee.py --replay path/to/match.json --record
```

Replay uses no model clients and takes about 75 seconds, including a four-second hold on
the result. Each move gets at least 0.4 seconds. `--record` samples replay every quarter second
and writes `replay.mp4` and `replay.gif` next to the input. Use `--no-app` for a dry run
with mocked CLI calls and waits.

`out/` is gitignored. Copy the outputs you choose to keep into `bench/match/results/`.

## Checks

```sh
python3 -m py_compile bench/match/referee.py bench/match/test_referee.py
python3 bench/match/referee.py --help
python3 -m unittest discover -s bench/match -v
```
