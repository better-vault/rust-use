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

## Timing and fairness

- Both players start from the standard chess position and receive the same turn instructions, with
  their color, opponent and remaining time filled in. Each attempt starts a fresh headless
  process in an empty working directory. Claude Code uses the `opus` alias with Bash restricted to
  `rust-use`. Codex targets `gpt-6.2-sol` with the requested workspace-write settings.
- The Python referee measures both clocks with monotonic time and sends their values to the demo
  for display. Each turn includes client startup, board verification and any retry. The referee
  stops the player at the deadline. Only an accepted move earns the increment. A move played before
  the deadline still needs the player to finish its turn within the allotted time.
- Referee commands require a fresh per-match token. The demo receives it at launch, and each
  player starts with an environment free of the token.
- The board supplies legality and SAN. The referee checks that exactly one ply was added to
  the accepted history and the turn flipped, rolls back invalid attempts, and gives one retry
  on the same clock. Two failed attempts forfeit the game. The report counts failed attempts,
  including any attempt interrupted by the clock. The models' replies are saved during the
  match for usage accounting, while the board determines which move was played.
- Thinking time is the clock time spent per turn, including retries and any unfinished turn.
  Average and longest think use that same set of turns. Match wall time runs from the first turn
  through the displayed result. Build, app startup and video post-processing are outside it.
- Opus input includes uncached input, cache creation and cache reads. Sol input uses its reported
  input count, which includes cached input. Charges and usage include any failed attempts with
  reported usage. A total is unavailable if any contributing attempt lacks that metric. The
  on-screen token counter uses known counts. Opus cost comes from its result events. Sol is
  billed to the ChatGPT plan and reports no per-call price.

## Output and video

Each match writes `match.json`, `match.pgn` and `report.md` in a timestamped folder under
`bench/match/out/`. Attempt logs and working directories under `out/sessions/` are temporary.
For debugging, the most recent failed attempt's stdout and stderr are retained as
`last-failed.jsonl` and `last-failed.stderr.log` in the run folder.

`--record` needs Swift, FFmpeg with H.264 encoding, and Screen Recording permission for the
terminal. The chess window stays on top while playing and for three captures after the result.
Screenshots are taken every two seconds. Successful capture produces `match.mp4` and
`match.gif`, each about 75 seconds long with a four-second final-frame hold. The referee
deletes the source frames after assembly. A capture failure leaves the game running and prints
a warning.

`out/` is gitignored. Copy the outputs you choose to keep into `bench/match/results/`.

## Checks

```sh
python3 -m py_compile bench/match/referee.py bench/match/test_referee.py
python3 bench/match/referee.py --help
python3 -m unittest discover -s bench/match -v
```
