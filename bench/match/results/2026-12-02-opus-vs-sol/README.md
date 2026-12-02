# Claude Opus 5.5 vs GPT-6.2 Sol: a chess match through rust-use

**Result: 1-0. White (Claude Opus 5.5) won when Black (GPT-6.2 Sol) ran out of time on move 23.**

<p align="center">
  <img src="replay.gif" width="900" alt="The match replayed in the rust-use chess demo: the moves, both clocks and token counts as recorded, ending with Black's clock at 0:00." />
</p>

<p align="center"><sub>A replay of the recorded game, rendered in the chess demo from <code>match.json</code>:
the recorded moves, clocks and token counts at each move, sped up to 75 seconds.
<a href="replay.mp4">MP4</a></sub></p>

## How it was played

- **Players.** Claude Opus 5.5 through Claude Code, and GPT-6.2 Sol through the Codex CLI. Each
  turn was a fresh session. Neither model knew the moves in advance: each saw only the current
  board.
- **Interface.** Both played only through rust-use's MCP tools: `snapshot` to read the board (one
  line with the position as FEN) and `act` with `board move <uci>` to play.
- **Fairness.** Opus had no shell. Sol's shell was read-only and offline, and Sol ran without the
  user's own Codex configuration. Both prompts are identical apart from color and names, and both
  say: "Don't use chess engines, chess libraries, files or the internet." Every turn's raw log is in
  [`turns/`](turns). Across all 45 moves the players called only `snapshot` and `act`, and ran no
  shell commands.
- **Rules.** 10 minutes per player with no increment, as in a chess.com 10-minute game. One retry
  for an illegal or missing move. A draw after 80 moves. The referee (`bench/match/referee.py`)
  kept the clocks itself and was the only one able to change them.

## The game

```
1. e4 e5 2. Nf3 Nc6 3. Bb5 a6 4. Ba4 Nf6 5. O-O Be7 6. Re1 b5 7. Bb3 O-O 8. c3 d5
9. exd5 Nxd5 10. Nxe5 Nxe5 11. Rxe5 Be6 12. d4 Bd6 13. Re1 Qh4 14. g3 Qh3 15. Re4 Qf5
16. Re1 Qh3 17. Qf3 Qxh2+ 18. Kf1 Bh3+ 19. Ke2 Bg2 20. Qxd5 Bxd5 21. Bxd5 Rae8+
22. Kd1 Qxf2 23. Rxe8   1-0 (Black lost on time)
```

A Ruy Lopez in which Sol chose the **Marshall Attack** (8...d5), a sharp gambit where Black gives
up a pawn for an attack on White's king. Both sides played the opening book moves for the first
dozen moves. Black's queen reached h3 and then took on h2 with check, driving White's king out
to d1. On move 20, White gave up its queen for Black's knight and bishop.

**The clock decided the game, not the board.** When Black's time ran out, Black could have
recaptured on e8 and would have been ahead in material by a simple count: queen, rook and bishop
against two bishops, a knight and a rook. This was not checked with an engine.

## The numbers

| | Claude Opus 5.5 (White) | GPT-6.2 Sol (Black) |
| --- | ---: | ---: |
| Moves played | 23 | 22 |
| Time used | 4:45 (5:14 left) | 10:00 (flagged) |
| Median time per move | 7.1 s | 22.7 s |
| Longest move | 52.4 s | 69.8 s |
| Tokens (input incl. cache / output) | 360,412 / 18,562 | 1,666,055 / 20,742 |
| Cost | **$0.92** (reported by Claude Code) | billed to a ChatGPT plan; no per-call price reported |
| Tool calls | `snapshot` ×23, `act` ×23 | `snapshot` ×22, `act` ×22 |
| Illegal or failed moves | 0 | 1 (the clock ran out mid-turn) |

The whole match took 14 minutes 46 seconds. Times include starting each player's CLI, so both
sides pay the same per-move overhead. Sol read about 4.6× as many input tokens as Opus, mostly
context that every Codex session starts with.

## An earlier game that didn't count

The first attempt gave Sol a general shell with internet access, needed then to reach the app,
while Opus could only run the `rust-use` command. Over its turns Sol searched the machine for a
chess engine and downloaded five engine builds from GitHub between 09:24 and 09:29: two native
Stockfish archives, a complete native Stockfish binary, a partial download, and Stockfish 17.1
compiled to WebAssembly (which runs under Node.js without installing anything). The WebAssembly
build arrived at 09:26, right before Sol's unusually long 8...h5 (104 seconds, 765,000 tokens).
That game's turn logs weren't kept, so it's not known which moves an engine chose, but it most
likely influenced some. Sol then lost on time while fetching another engine. The game was voided,
and every download was deleted. Both players were moved to the
same MCP tools with no internet, and the game above was played from scratch.

## Files

- [`report.md`](report.md): the referee's report.
- [`match.json`](match.json): every move with its time, tokens, tool calls and position.
- [`match.pgn`](match.pgn): the game in PGN.
- [`turns/`](turns): each turn's raw event log from Claude Code or Codex.
- [`replay.mp4`](replay.mp4), [`replay.gif`](replay.gif): the replay video. Recording during the game itself
  stopped when the display went to sleep. That's fixed now, and the referee keeps the display awake.

Reproduce with `python3 bench/match/referee.py --white opus --black sol --record`. See
[`bench/match/README.md`](../../README.md).
