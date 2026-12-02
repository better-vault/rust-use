#!/usr/bin/env python3
"""Run or replay a clocked match through the chess demo's rust-use CLI."""

import argparse
from collections import Counter
from contextlib import ExitStack, contextmanager, nullcontext, suppress
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from decimal import Decimal
import json
import os
from pathlib import Path
import random
import re
import secrets
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
import threading
import time


HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
OUT = HERE / "out"
DEBUG = ROOT / "target" / "debug"
MCP_ARGS = ["--app", "chess", "mcp"]
REFEREE_TOKEN_ENV = "RUST_USE_REFEREE_TOKEN"
NAMES = {"opus": "Claude Opus 5.5", "sol": "GPT-6.2 Sol", "random": "Random"}
COLORS = {"w": "White", "b": "Black"}
OTHER = {"w": "b", "b": "w"}
SCORES = {"w": "1-0", "b": "0-1"}
POLL_SECONDS = 0.25
VIDEO_SECONDS = 75
FINAL_HOLD_SECONDS = 4
MIN_PLY_SECONDS = 0.4
UCI = re.compile(r"[a-h][1-8][a-h][1-8][qrbn]?")

WINDOW_ID_SWIFT = """
import CoreGraphics
import Foundation
let pid = Int(CommandLine.arguments.last ?? "")
func chessWindow() -> Int? {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID)
        as? [[String: Any]] ?? []
    for window in windows {
        guard window[kCGWindowOwnerName as String] as? String == "chess-demo",
              window[kCGWindowOwnerPID as String] as? Int == pid,
              let bounds = window[kCGWindowBounds as String] as? [String: Any],
              let width = bounds["Width"] as? Double, width > 500,
              let id = window[kCGWindowNumber as String] as? Int else { continue }
        return id
    }
    return nil
}
for _ in 0..<20 {
    if let id = chessWindow() {
        print(id)
        break
    }
    Thread.sleep(forTimeInterval: 0.25)
}
"""


class MatchError(Exception):
    """A match setup or referee failure."""


@dataclass(frozen=True)
class Position:
    fen: str
    turn: str
    last: str | None = None
    status: str | None = None

    @property
    def fullmove(self):
        return int(self.fen.split()[5])


@dataclass(frozen=True)
class Usage:
    input_tokens: int | None = None
    output_tokens: int | None = None
    cost_usd: float | None = None

    @property
    def tokens(self):
        return sum_complete((self.input_tokens, self.output_tokens))


@dataclass(frozen=True)
class Result:
    score: str
    reason: str

    @property
    def text(self):
        return f"{self.score.replace('1/2', '½')} {self.reason}"


def clock_text(ms):
    minutes, seconds = divmod(ms // 1_000, 60)
    return f"{minutes}:{seconds:02d}"


def sum_complete(values):
    values = list(values)
    return None if None in values else sum(values)


def sum_known(values):
    known = [value for value in values if value is not None]
    return sum(known) if known else None


def total_usage(records):
    cost = sum_known(
        Decimal(str(record["cost_usd"])) for record in records if record["cost_usd"] is not None
    )
    return {
        **{
            key: sum_known(record[key] for record in records)
            for key in ("input_tokens", "output_tokens", "tokens")
        },
        "cost_usd": float(cost) if cost is not None else None,
    }


def metrics(usage):
    return {**asdict(usage), "tokens": usage.tokens}


def json_events(lines):
    for line in lines:
        try:
            event = json.loads(line)
        except (ValueError, UnicodeError):
            continue
        if isinstance(event, dict):
            yield event


def token_count(value):
    return value if type(value) is int and value >= 0 else None


def parse_usage(player, lines):
    if player == "random":
        return Usage(0, 0)
    if player == "opus":
        result = {}
        for event in json_events(lines):
            if event.get("type") == "result":
                result = event
        usage = result.get("usage")
        usage = usage if isinstance(usage, dict) else {}
        cost = result.get("total_cost_usd")
        return Usage(
            sum_complete(
                token_count(usage.get(key, default))
                for key, default in (
                    ("input_tokens", None),
                    ("cache_creation_input_tokens", 0),
                    ("cache_read_input_tokens", 0),
                )
            ),
            token_count(usage.get("output_tokens")),
            cost if type(cost) in (int, float) and 0 <= cost < float("inf") else None,
        )

    usages = []
    for event in json_events(lines):
        usage = event.get("usage")
        if event.get("type") == "turn.completed" and isinstance(usage, dict):
            usages.append(Usage(
                token_count(usage.get("input_tokens")),
                sum_complete(
                    token_count(usage.get(key, default))
                    for key, default in (("output_tokens", None), ("reasoning_output_tokens", 0))
                ),
            ))
    return Usage(
        sum_known(usage.input_tokens for usage in usages),
        sum_known(usage.output_tokens for usage in usages),
    )


def opus_tools(events):
    for event in events:
        message = event.get("message")
        if event.get("type") != "assistant" or not isinstance(message, dict):
            continue
        content = message.get("content")
        if not isinstance(content, list):
            continue
        for block in content:
            if not isinstance(block, dict) or block.get("type") != "tool_use":
                continue
            name = block.get("name")
            if not isinstance(name, str):
                continue
            tool = {"name": name.removeprefix("mcp__rust-use__")}
            arguments = block.get("input")
            if name == "Bash" and isinstance(arguments, dict) and isinstance(arguments.get("command"), str):
                tool["command"] = arguments["command"]
            yield tool


def codex_tools(events):
    seen = set()
    for event in events:
        item = event.get("item")
        if event.get("type") not in ("item.started", "item.completed") or not isinstance(item, dict):
            continue
        if item.get("type") == "mcp_tool_call" and isinstance(item.get("tool"), str):
            server, name = item.get("server"), item["tool"]
            tool = {"name": name if server == "rust-use" or not server else f"mcp__{server}__{name}"}
        elif item.get("type") == "command_execution" and isinstance(item.get("command"), str):
            tool = {"name": "command_execution", "command": item["command"]}
        else:
            continue
        item_id = item.get("id")
        if isinstance(item_id, str):
            if item_id in seen:
                continue
            seen.add(item_id)
        yield tool


def parse_tools(player, lines):
    if player == "opus":
        return list(opus_tools(json_events(lines)))
    if player == "sol":
        return list(codex_tools(json_events(lines)))
    return []


class ChessCli:
    def __init__(self, env=None, referee_token=None):
        self.env = env
        self.referee_token = referee_token

    def call(self, *args, timeout=3):
        return subprocess.run(
            ["rust-use", *args],
            env=self.env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )

    def request(self, *args, label=None):
        label = label or " ".join(args)
        try:
            reply = self.call("--app", "chess", *args)
        except subprocess.TimeoutExpired:
            raise MatchError(f"rust-use {label} timed out") from None
        if reply.returncode:
            detail = reply.stderr.strip() or reply.stdout.partition("\n")[0]
            if self.referee_token:
                detail = detail.replace(self.referee_token, "[redacted]")
            raise MatchError(f"rust-use {label} failed ({reply.returncode}): {detail}")
        return reply.stdout

    def referee(self, command, *args):
        if not self.referee_token:
            raise MatchError("Referee token unavailable")
        return self.request(
            "raw", "referee", self.referee_token, command, *(str(arg) for arg in args),
            label=f"referee {command}",
        )

    def act(self, script):
        return self.request("act", script)

    def position(self):
        for line in self.request("snapshot").splitlines():
            if re.match(r"^@\d+ board ", line):
                fields = dict(
                    field.split("=", 1) for field in shlex.split(line)[3:] if "=" in field
                )
                fen, turn = fields.get("", ""), fields.get("turn")
                parts = fen.split()
                if len(parts) == 6 and turn in COLORS and turn == parts[1]:
                    return Position(fen, turn, fields.get("last"), fields.get("status"))
        raise MatchError("Could not read the board position from the chess snapshot")

    def moves(self):
        return self.referee("moves").splitlines()


def validate_turn(before, after, accepted, history):
    """The board's own legal-move history ties its new FEN to the accepted position."""
    if history[:len(accepted)] != accepted:
        return "The previously played moves were changed."
    added = len(history) - len(accepted)
    if added > 1:
        return "More than one ply was played, including a move for your opponent."
    if added == 0:
        return "No legal move was played."
    if (
        before.fen == after.fen
        or after.turn != OTHER[before.turn]
        or after.fullmove != before.fullmove + (before.turn == "b")
        or int(after.fen.split()[4]) not in (0, int(before.fen.split()[4]) + 1)
        or not UCI.fullmatch(after.last or "")
    ):
        return "The board did not advance by one legal move for your side."
    return None


def restore_position(cli, before, plies, history):
    # An invalid turn usually only needs board undo. If it rewrote earlier
    # history, replay the missing accepted moves after undoing the divergent ones.
    common = 0
    for ply, san in zip(plies, history):
        if ply["san"] != san:
            break
        common += 1
    for _ in history[common:]:
        cli.act("board undo")
    for ply in plies[common:]:
        cli.act(f"board move {ply['uci']}")
    if cli.position() != before or cli.moves() != [ply["san"] for ply in plies]:
        raise MatchError("Could not restore the position before the failed attempt")


def end_condition(position, max_moves, flagged=None, forfeited=None):
    if flagged:
        return Result(SCORES[OTHER[flagged]], f"{COLORS[flagged]} lost on time")
    if forfeited:
        return Result(SCORES[OTHER[forfeited]], f"{COLORS[forfeited]} forfeits (no legal move played)")
    if position.status == "checkmate":
        return Result(SCORES[OTHER[position.turn]], f"{COLORS[position.turn]} checkmated")
    if position.status in {"stalemate", "draw"}:
        return Result("1/2-1/2", position.status)
    if position.fullmove > max_moves:
        return Result("1/2-1/2", "move limit")
    return None


@contextmanager
def child(command, **kwargs):
    """Reap the child and stop any shell tools left in its process group."""
    process = subprocess.Popen(command, stdin=subprocess.DEVNULL, start_new_session=True, **kwargs)
    try:
        yield process
    finally:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()


def wait_for_app(cli, process):
    deadline = time.monotonic() + 20
    while (left := deadline - time.monotonic()) > 0:
        if process.poll() is not None:
            raise MatchError(f"chess-demo exited during startup ({process.returncode})")
        try:
            hello = cli.call("--app", "chess", "raw", "hello", timeout=min(left, 1))
        except subprocess.TimeoutExpired:
            continue
        if hello.returncode == 0 and hello.stdout.startswith("rust-use "):
            if process.poll() is None:
                return
            break
        time.sleep(min(POLL_SECONDS, max(0, deadline - time.monotonic())))
    raise MatchError("chess-demo did not answer hello within 20 seconds")


def random_turn(seed):
    rng = random.Random(seed)
    cli = ChessCli()
    reply = cli.call("--app", "chess", "act", "board move a1a1")
    error = re.search(r"\(legal: ([^)]+)\)", reply.stdout.partition("\n")[0])
    if reply.returncode != 1 or error is None:
        raise MatchError("The fake player's probe did not return a legal move list")
    moves = error[1].split()
    if not moves or any(not UCI.fullmatch(move) for move in moves):
        raise MatchError("The fake player received an invalid legal move list")
    move = rng.choice(moves)
    time.sleep(rng.uniform(0.3, 1.5))
    cli.act(f"board move {move}")
    print(json.dumps({"move": move}), flush=True)


def player_command(player, prompt, work, mcp_config, rng):
    if player == "opus":
        return [
            "claude", "-p", prompt, "--model", "opus", "--output-format", "stream-json",
            "--verbose", "--no-session-persistence", "--setting-sources", "",
            "--strict-mcp-config", "--mcp-config", str(mcp_config), "--tools", "",
            "--allowedTools", "mcp__rust-use__*",
        ]
    if player == "sol":
        return [
            "codex", "exec", "-m", "gpt-6.2-sol", "--ignore-user-config", "-s", "read-only",
            "-c", f"mcp_servers.rust-use.command={json.dumps(str(DEBUG / 'rust-use'), ensure_ascii=False)}",
            "-c", f"mcp_servers.rust-use.args={json.dumps(MCP_ARGS, separators=(',', ':'))}",
            "-c", 'mcp_servers.rust-use.default_tools_approval_mode="approve"', "--skip-git-repo-check",
            "--ephemeral", "--json", "-C", str(work), prompt,
        ]
    return [sys.executable, str(HERE / "referee.py"), "--random-turn", str(rng.getrandbits(64))]


def run_attempt(env, deadline, command, work, raw):
    with raw.open("wb") as output:
        with child(command, cwd=work, env=env, stdout=output, stderr=subprocess.DEVNULL) as process:
            try:
                process.wait(timeout=max(0, deadline - time.monotonic()))
            except subprocess.TimeoutExpired:
                pass  # Leaving the context kills and reaps the player.
    return process.returncode


def append_turn_log(raw, turn_log):
    if not raw.exists():
        return []
    data = raw.read_bytes()
    if data:
        with turn_log.open("a+b") as log:
            if log.tell():
                log.seek(-1, os.SEEK_END)
                if log.read(1) != b"\n":
                    log.write(b"\n")
            log.write(data)
    return data.splitlines()


def play_match(cli, options, players, output, sessions):
    template = (HERE / "prompt.md").read_text(encoding="utf-8")
    log_dir = output / "turns"
    log_dir.mkdir()
    rng = random.Random(options.seed)
    plies = []
    clocks = {side: options.minutes * 60 for side in COLORS}
    turns = {side: [] for side in COLORS}
    unfinished = None
    position = cli.position()
    result = None
    started = time.monotonic()

    while result is None:
        side = position.turn
        player = players[side]
        name = NAMES[player]
        before = position
        accepted = [ply["san"] for ply in plies]
        ply_number = len(plies) + 1
        turn_log = log_dir / f"{ply_number}-{side}.jsonl"
        turn_log.touch()
        attempts = []
        tools = []
        failure = None
        stopped_at = None
        cli.referee("status", f"{name} is thinking…")
        cli.referee("start", side)
        deadline = time.monotonic() + clocks[side]

        for attempt in (1, 2):
            now = time.monotonic()
            if now >= deadline:
                result = end_condition(before, options.max_moves, flagged=side)
                break
            prompt = template.format(
                color=COLORS[side], opponent=NAMES[players[OTHER[side]]],
                clock=clock_text(round((deadline - now) * 1_000)),
            )
            if failure:
                prompt += f"\nRetry after the referee restored the position. {failure}\n"
            with tempfile.TemporaryDirectory(dir=sessions, prefix="attempt-") as directory:
                attempt_dir = Path(directory)
                work = attempt_dir / "work"
                work.mkdir()
                raw = attempt_dir / "stdout.jsonl"
                config = attempt_dir / "mcp.json"
                if player == "opus":
                    config.write_text(json.dumps({"mcpServers": {"rust-use": {
                        "command": str(DEBUG / "rust-use"), "args": MCP_ARGS,
                    }}}) + "\n", encoding="utf-8")
                command = player_command(player, prompt, work, config, rng)
                try:
                    exit_code = run_attempt(cli.env, deadline, command, work, raw)
                    position = cli.position()
                    history = cli.moves()
                    failure = validate_turn(before, position, accepted, history)
                    now = time.monotonic()
                    if now >= deadline:
                        failure = "The clock expired."
                        result = end_condition(before, options.max_moves, flagged=side)
                    # A first failure leaves the same deadline in effect through rollback and retry.
                    if result is not None or failure is None or attempt == 2:
                        stopped_at = now
                        cli.referee("stop")
                finally:
                    lines = append_turn_log(raw, turn_log)
            usage = parse_usage(player, lines)
            attempts.append({"exit_code": exit_code, "failure": failure, **metrics(usage)})
            tools.extend(parse_tools(player, lines))
            if failure:
                restore_position(cli, before, plies, history)
                position = before
                if result is None and attempt == 2:
                    result = end_condition(before, options.max_moves, forfeited=side)
            if result is not None or failure is None:
                break

        if stopped_at is None:
            stopped_at = deadline
            cli.referee("stop")
        remaining = max(0, deadline - stopped_at)
        think_ms = round((clocks[side] - remaining) * 1_000)
        clocks[side] = remaining
        turn = {
            "ply": ply_number,
            "side": side,
            "think_ms": think_ms,
            **total_usage(attempts),
            "tools": tools,
            "attempts": len(attempts),
            "attempt_log": attempts,
        }
        turns[side].append(turn)
        if result is None:
            clocks[side] += options.increment
            plies.append({
                "uci": position.last, "san": history[-1],
                "fen_after": position.fen, **turn,
            })
            result = end_condition(position, options.max_moves)
        else:
            unfinished = turn
        cli.referee("clock", *(round(seconds * 1_000) for seconds in clocks.values()))
        cli.referee(
            "tokens",
            *(sum_known(turn["tokens"] for turn in turns[color]) or 0 for color in COLORS),
        )

    show_result(cli, result.text)
    totals = {}
    for side, side_turns in turns.items():
        times = [turn["think_ms"] for turn in side_turns]
        totals[side] = {
            "moves": sum(ply["side"] == side for ply in plies),
            "think_ms": sum(times),
            "clock_left_ms": round(clocks[side] * 1_000),
            "average_think_ms": sum(times) / len(times) if times else 0,
            "longest_think_ms": max(times, default=0),
            "failed_attempts": sum(
                attempt["failure"] is not None for turn in side_turns for attempt in turn["attempt_log"]
            ),
            **total_usage(side_turns),
        }
    return {
        "players": {side: {"id": player, "name": NAMES[player]} for side, player in players.items()},
        "time_control": {"initial_seconds": options.minutes * 60, "increment_seconds": options.increment},
        "max_moves": options.max_moves,
        "seed": options.seed,
        "result": result.score,
        "termination": result.reason,
        "result_text": result.text,
        "plies": plies,
        "unfinished_turn": unfinished,
        "totals": totals,
        "wall_seconds": time.monotonic() - started,
    }


def show_result(cli, text):
    cli.referee("status")
    cli.referee("result", text)


def replay_scale(think_seconds):
    """Fit the scaled delays and their per-turn floor into the video duration."""
    budget = VIDEO_SECONDS - FINAL_HOLD_SECONDS
    total = sum(think_seconds)
    if not total or len(think_seconds) * MIN_PLY_SECONDS >= budget:
        return 0.0
    low, high = 0.0, budget / total
    for _ in range(40):
        scale = (low + high) / 2
        if sum(max(MIN_PLY_SECONDS, seconds * scale) for seconds in think_seconds) > budget:
            high = scale
        else:
            low = scale
    return low


def setup_board(cli, names, initial_ms):
    cli.act("board reset")
    cli.referee("players", " | ".join(names[side] for side in COLORS))
    cli.referee("clock", initial_ms, initial_ms)
    cli.referee("tokens", 0, 0)


def replay_match(cli, match, sleep):
    control = match["time_control"]
    initial_ms = control["initial_seconds"] * 1_000
    increment_ms = control["increment_seconds"] * 1_000
    plies = match["plies"]
    unfinished = match.get("unfinished_turn")
    turns = [*plies, unfinished] if unfinished else plies
    scale = replay_scale([turn["think_ms"] / 1_000 for turn in turns])
    clocks = dict.fromkeys(COLORS, initial_ms)
    tokens = dict.fromkeys(COLORS, 0)

    for index, turn in enumerate(turns):
        side = turn["side"]
        moved = index < len(plies)
        move = turn["uci"] if moved else None
        if moved and (not isinstance(move, str) or not UCI.fullmatch(move)):
            raise MatchError(f"Invalid UCI move in replay at ply {index + 1}: {move!r}")
        target_ms = max(0, clocks[side] - turn["think_ms"]) if moved else 0
        delay_ms = round(max(MIN_PLY_SECONDS * 1_000, turn["think_ms"] * scale))
        cli.referee("start", side, delay_ms, target_ms)
        sleep(delay_ms / 1_000)
        if moved:
            cli.act(f"board move {move}")
        cli.referee("stop")
        clocks[side] = target_ms + (increment_ms if moved else 0)
        cli.referee("clock", *clocks.values())
        tokens[side] += turn.get("tokens") or 0
        cli.referee("tokens", *tokens.values())
    show_result(cli, match["result_text"])


@contextmanager
def show_abort_result(cli):
    try:
        yield
    except (Exception, KeyboardInterrupt) as error:
        text = "Match interrupted" if isinstance(error, KeyboardInterrupt) else "Match aborted (referee error)"
        # The original failure may have left the app unreachable.
        with suppress(MatchError, OSError, subprocess.SubprocessError):
            show_result(cli, text)
        raise


def move_pairs(plies):
    return [
        f"{i // 2 + 1}. " + " ".join(ply["san"] for ply in plies[i:i + 2])
        for i in range(0, len(plies), 2)
    ]


def write_pgn(path, match):
    control = match["time_control"]
    time_control = str(control["initial_seconds"])
    if control["increment_seconds"]:
        time_control += f"+{control['increment_seconds']}"
    tags = {
        "Event": "rust-use match",
        "White": match["players"]["w"]["name"],
        "Black": match["players"]["b"]["name"],
        "Result": match["result"],
        "TimeControl": time_control,
    }
    header = "\n".join(f"[{key} {json.dumps(value, ensure_ascii=False)}]" for key, value in tags.items())
    moves = textwrap.fill(" ".join([*move_pairs(match["plies"]), match["result"]]), width=79)
    path.write_text(f"{header}\n\n{moves}\n", encoding="utf-8")


def write_report(path, match):
    lines = ["# rust-use match", "", f"**{match['result_text']}**", "", "## Moves", ""]
    lines.extend(move_pairs(match["plies"]) or ["No moves played."])
    lines.extend(("", "## Players"))
    turns = match["plies"]
    if match["unfinished_turn"]:
        turns = [*turns, match["unfinished_turn"]]
    for side, player in match["players"].items():
        total = match["totals"][side]
        cost = total["cost_usd"]
        if player["id"] == "sol":
            cost_text = "billed to the ChatGPT plan; no per-call price reported"
        elif player["id"] == "random":
            cost_text = "no model calls"
        else:
            cost_text = "unavailable" if cost is None else f"${Decimal(str(cost)):f} USD"
        token_text = [
            "unavailable" if total[key] is None else f"{total[key]:,}"
            for key in ("input_tokens", "output_tokens")
        ]
        tools = [tool for turn in turns if turn["side"] == side for tool in turn["tools"]]
        counts = Counter(tool["name"] for tool in tools)
        tool_text = ", ".join(f"{name} ×{count}" for name, count in counts.items()) or "none recorded"
        lines.extend((
            "",
            f"### {COLORS[side]} — {player['name']}",
            "",
            f"- Moves played — {total['moves']}",
            f"- Thinking time used — {total['think_ms'] / 1_000:.3f} s",
            f"- Clock left — {clock_text(total['clock_left_ms'])}",
            f"- Average think — {total['average_think_ms'] / 1_000:.3f} s",
            f"- Longest think — {total['longest_think_ms'] / 1_000:.3f} s",
            f"- Tokens — {token_text[0]} input including cache, {token_text[1]} output",
            f"- Cost — {cost_text}",
            f"- Failed attempts — {total['failed_attempts']}",
            f"- **Tools used** — {tool_text}",
        ))
        commands = [tool["command"] for tool in tools if "command" in tool]
        if commands:
            lines.extend(("- **Shell commands**", ""))
            lines.extend(f"      {json.dumps(command, ensure_ascii=False)}" for command in commands)
    lines.extend(("", f"Total match wall time — {match['wall_seconds']:.3f} s", ""))
    path.write_text("\n".join(lines), encoding="utf-8")


def write_outputs(output, match):
    (output / "match.json").write_text(
        json.dumps(match, indent=2, ensure_ascii=False) + "\n", encoding="utf-8",
    )
    write_pgn(output / "match.pgn", match)
    write_report(output / "report.md", match)


def warn_video(message):
    print(f"Warning: {message}", file=sys.stderr, flush=True)


def find_window(app_pid):
    try:
        lookup = subprocess.run(
            ["swift", "-e", WINDOW_ID_SWIFT, str(app_pid)],
            check=True, capture_output=True, text=True, timeout=20,
        )
        window_id = lookup.stdout.strip()
        if window_id.isdecimal():
            return window_id
        warn_video("The on-screen chess window could not be found. Recording skipped.")
    except (OSError, subprocess.SubprocessError):
        warn_video("Swift could not look up the chess window. Recording skipped.")
    return None


class Recorder:
    def __init__(self, output, window_id, replay=False):
        self.frames = Path(tempfile.mkdtemp(prefix="frames-", dir=output))
        self.replay = replay
        self.finished = threading.Event()
        self.cancelled = threading.Event()
        self.count = 0
        self.failed = 0
        self.thread = threading.Thread(target=self.capture, args=(window_id,))

    def capture(self, window_id):
        interval = 0.25 if self.replay else 2
        consecutive_failures = 0
        warned = False
        pending = self.frames / "capture.jpg"

        def capture_frame():
            nonlocal consecutive_failures, warned
            frame = self.frames / f"{self.count:06d}.jpg"
            try:
                pending.unlink(missing_ok=True)
                subprocess.run(
                    ["screencapture", "-x", "-o", "-t", "jpg", f"-l{window_id}", str(pending)],
                    check=True, capture_output=True, timeout=5,
                )
                if not pending.is_file() or pending.stat().st_size == 0:
                    raise MatchError("screencapture did not write an image")
                pending.replace(frame)
            except (OSError, subprocess.SubprocessError, MatchError) as error:
                self.failed += 1
                consecutive_failures += 1
                if consecutive_failures >= 10 and not warned:
                    detail = getattr(error, "stderr", None) or str(error)
                    if isinstance(detail, bytes):
                        detail = detail.decode(errors="replace")
                    warn_video(f"capture keeps failing: {detail.strip()}")
                    warned = True
                return False
            self.count += 1
            consecutive_failures = 0
            return True

        while not self.finished.is_set() and not self.cancelled.is_set():
            deadline = time.monotonic() + interval
            capture_frame()
            self.finished.wait(max(0, deadline - time.monotonic()))
        for _ in range(3):
            if self.cancelled.wait(interval):
                return
            if capture_frame() and self.replay:
                return

    def assemble(self, output):
        stem = "replay" if self.replay else "match"
        mp4 = output / f"{stem}.mp4"
        gif = output / f"{stem}.gif"
        ffmpeg = ["ffmpeg", "-loglevel", "error", "-y"]
        try:
            if self.count < 2:
                warn_video(f"Recording skipped. Captured {self.count} frames, need at least 2.")
                return
            commands = [
                (mp4, [
                    "-framerate", f"{self.count}/{VIDEO_SECONDS - FINAL_HOLD_SECONDS}",
                    "-start_number", "0",
                    "-i", str(self.frames / "%06d.jpg"),
                    "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2:out_range=tv,"
                           f"fps=30,tpad=stop_mode=clone:stop_duration={FINAL_HOLD_SECONDS}",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-color_range", "tv",
                    "-movflags", "+faststart",
                ]),
                (gif, [
                    "-i", str(mp4),
                    "-vf", "fps=10,scale=960:-2:flags=lanczos,split[a][b];"
                           "[a]palettegen[p];[b][p]paletteuse=dither=bayer:bayer_scale=4",
                ]),
            ]
            for destination, args in commands:
                staged = self.frames / destination.name
                try:
                    subprocess.run([*ffmpeg, *args, str(staged)], check=True)
                    staged.replace(destination)
                except (OSError, subprocess.CalledProcessError) as error:
                    warn_video(f"Could not assemble {destination.name}. ({error})")
                    return
        finally:
            shutil.rmtree(self.frames)


def integer_at_least(minimum):
    def parse(value):
        try:
            number = int(value)
        except ValueError:
            number = minimum - 1
        if number < minimum:
            raise argparse.ArgumentTypeError(f"expected an integer at least {minimum}")
        return number

    return parse


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--white", choices=NAMES, help="White player (default: opus)")
    parser.add_argument("--black", choices=NAMES, help="Black player (default: sol)")
    parser.add_argument("--minutes", type=integer_at_least(1), default=10, help="minutes per side (default: 10)")
    parser.add_argument("--increment", type=integer_at_least(0), default=0, help="seconds added per move (default: 0)")
    parser.add_argument("--max-moves", type=integer_at_least(1), default=80, help="full-move limit (default: 80)")
    parser.add_argument("--record", action="store_true", help="capture the game as MP4 and GIF")
    parser.add_argument("--fake", action="store_true", help="use the built-in random player on both sides")
    parser.add_argument("--seed", type=int, help="seed for the built-in random player")
    parser.add_argument("--replay", type=Path, metavar="MATCH_JSON", help="replay a recorded match")
    parser.add_argument("--no-app", action="store_true", help="dry-run a replay with mocked CLI calls and waits")
    options = parser.parse_args(argv)
    if options.replay and (options.white or options.black or options.fake):
        parser.error("--replay cannot be combined with --white, --black, or --fake")
    if options.no_app and not options.replay:
        parser.error("--no-app requires --replay")
    options.white = options.white or "opus"
    options.black = options.black or "sol"
    return options


@contextmanager
def launch_app(options, players):
    subprocess.run(["cargo", "build", "-p", "chess-demo", "-p", "rust-use-cli"], cwd=ROOT, check=True)
    env = os.environ.copy()
    env.pop(REFEREE_TOKEN_ENV, None)
    env["PATH"] = os.pathsep.join((str(DEBUG), env.get("PATH", os.defpath)))
    referee_token = secrets.token_hex(16)
    cli = ChessCli(env, referee_token)
    app_env = {**env, REFEREE_TOKEN_ENV: referee_token}
    listed = cli.call("list")
    if listed.returncode:
        raise MatchError(f"rust-use list failed: {listed.stderr.strip()}")
    if "chess" in listed.stdout.splitlines():
        raise MatchError("A chess demo is already running. Close it before starting a match.")
    for player in set(players.values()):
        executable = {"opus": "claude", "sol": "codex"}.get(player)
        if executable and not shutil.which(executable, path=env["PATH"]):
            raise MatchError(f"Could not find {executable} on PATH")
    if options.record:
        app_env["RUST_USE_CHESS_ON_TOP"] = "1"
        print("The chess window will stay on top while recording.", flush=True)

    with ExitStack() as stack:
        if options.record or options.replay:
            try:
                stack.enter_context(child(["caffeinate", "-d", "-i", "-w", str(os.getpid())]))
            except OSError as error:
                warn_video(f"Could not start caffeinate. ({error})")
        app = stack.enter_context(child([str(DEBUG / "chess-demo")], cwd=ROOT, env=app_env))
        yield cli, app


def run(options):
    replay = options.replay is not None
    players = {}
    if replay:
        try:
            match = json.loads(options.replay.read_text(encoding="utf-8"))
        except (ValueError, OSError) as error:
            raise MatchError(f"Could not read replay {options.replay}: {error}") from error
        names = {side: match["players"][side]["name"] for side in COLORS}
        initial_ms = match["time_control"]["initial_seconds"] * 1_000
        output = options.replay.parent
    else:
        players = dict.fromkeys(COLORS, "random") if options.fake else {"w": options.white, "b": options.black}
        names = {side: NAMES[player] for side, player in players.items()}
        initial_ms = options.minutes * 60_000
        output = OUT / datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")

    sleep = time.sleep
    if options.no_app:
        from unittest.mock import Mock

        app_session = nullcontext((Mock(spec=ChessCli), None))
        sleep = Mock()
    else:
        app_session = launch_app(options, players)

    recorder = None
    try:
        with app_session as (cli, app):
            if not replay:
                sessions = OUT / "sessions"
                sessions.mkdir(parents=True, exist_ok=True)
                output.mkdir()
            with show_abort_result(cli):
                if app is not None:
                    wait_for_app(cli, app)
                setup_board(cli, names, initial_ms)
                if replay:
                    cli.referee("status", "Replay of a recorded match")
                if options.record and app is not None and (window_id := find_window(app.pid)):
                    recorder = Recorder(output, window_id, replay=replay)
                    recorder.thread.start()
                if replay:
                    replay_match(cli, match, sleep)
                else:
                    match = play_match(cli, options, players, output, sessions)
            if recorder:
                recorder.finished.set()
            if replay:
                sleep(FINAL_HOLD_SECONDS)
                if recorder:
                    recorder.cancelled.set()
            else:
                write_outputs(output, match)
            if recorder:
                recorder.thread.join()
    finally:
        if recorder:
            recorder.cancelled.set()
            recorder.finished.set()
            try:
                if recorder.thread.ident is not None:
                    recorder.thread.join()
            finally:
                recorder.assemble(output)
    capture_summary = f" Failed frames: {recorder.failed}." if recorder else ""
    if replay:
        mode = "Dry replay" if options.no_app else "Replay"
        print(
            f"{mode} completed {len(match['plies'])} plies. {match['result_text']}.{capture_summary}",
            flush=True,
        )
        return
    print(
        f"{match['players']['w']['name']} (White) vs {match['players']['b']['name']} (Black) "
        f"ended {match['result_text']} after {len(match['plies'])} plies and "
        f"{match['wall_seconds']:.1f} s. Results saved to {output.relative_to(ROOT)}.{capture_summary}",
        flush=True,
    )


class Interrupted(KeyboardInterrupt):
    def __init__(self, signum):
        self.signum = signum


def interrupt(signum, _frame):
    for handled in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(handled, signal.SIG_IGN)
    raise Interrupted(signum)


def main():
    for signum in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, interrupt)
    try:
        # Internal subprocess for the fake player, with the same deadline as a model.
        if sys.argv[1:2] == ["--random-turn"]:
            random_turn(int(sys.argv[2]))
        else:
            run(parse_args())
    except Interrupted as error:
        print("Match interrupted.", file=sys.stderr)
        return 128 + error.signum
    except (MatchError, OSError, subprocess.SubprocessError) as error:
        print(f"Match failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
