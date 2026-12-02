"""Tests for the match harness that need no running GUI or model clients."""

import json
from contextlib import nullcontext
from pathlib import Path
import random
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, call, patch

import referee


START = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
E4 = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
E5 = "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
BEFORE = referee.Position(START, "w")
AFTER = referee.Position(E4, "b", "e2e4")
TWO_PLIES = referee.Position(E5, "w", "e7e5")


class RefereeTests(unittest.TestCase):
    def workspace(self):
        referee.OUT.mkdir(exist_ok=True)
        directory = tempfile.TemporaryDirectory(dir=referee.OUT)
        self.addCleanup(directory.cleanup)
        return Path(directory.name)

    def test_opus_tokens_include_both_caches_and_reported_cost(self):
        lines = [
            '{"type":"assistant","usage":{"input_tokens":99,"output_tokens":99}}',
            json.dumps({
                "type": "result",
                "usage": {
                    "input_tokens": 2, "cache_creation_input_tokens": 3,
                    "cache_read_input_tokens": 5, "output_tokens": 7,
                },
                "total_cost_usd": 0.013,
            }),
            '{"type":"truncated"',
        ]
        usage = referee.parse_usage("opus", lines)
        self.assertEqual(usage, referee.Usage(10, 7, 0.013))
        self.assertEqual(usage.tokens, 17)
        self.assertIsNone(referee.parse_usage("opus", lines[:1]).tokens)

    def test_codex_sums_turn_completions_including_reasoning(self):
        lines = [
            b'{"type":"turn.completed","usage":{"input_tokens":12,"cached_input_tokens":7,'
            b'"output_tokens":2,"reasoning_output_tokens":3}}',
            b'{"type":"turn.completed","usage":{"input_tokens":8,"cached_input_tokens":6,'
            b'"output_tokens":4,"reasoning_output_tokens":1}}',
            b'{"type":"item.completed","usage":{"input_tokens":999,"output_tokens":999}}',
            b'incomplete event',
        ]
        self.assertEqual(referee.parse_usage("sol", lines), referee.Usage(20, 10))
        self.assertIsNone(referee.parse_usage("sol", lines[2:]).tokens)
        self.assertEqual(referee.parse_usage("random", []).tokens, 0)

    def test_totals_sum_reported_metrics_and_keep_zero(self):
        missing = referee.metrics(referee.Usage())
        turns = [
            referee.metrics(referee.Usage(12, 5, 0.01)),
            missing,
            referee.metrics(referee.Usage(8, 0, 0.02)),
        ]
        self.assertEqual(referee.total_usage(turns), referee.metrics(referee.Usage(20, 5, 0.03)))
        self.assertEqual(referee.total_usage([missing, turns[-1]])["output_tokens"], 0)
        self.assertEqual(referee.total_usage([missing]), missing)
        self.assertEqual(referee.total_usage([]), missing)

    def test_opus_tool_uses_and_shell_commands(self):
        lines = [
            '{"type":"assistant","message":{"content":[{"type":"text","text":"Looking"},'
            '{"type":"tool_use","name":"mcp__rust-use__snapshot","input":{}},'
            '{"type":"tool_use","name":"mcp__rust-use__act","input":{"script":"board move e2e4"}}]}}',
            '{"type":"assistant","message":{"content":['
            '{"type":"tool_use","name":"Bash","input":{"command":"pwd"}}]}}',
            '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"x"}]}}',
        ]
        self.assertEqual(referee.parse_tools("opus", lines), [
            {"name": "snapshot"}, {"name": "act"}, {"name": "Bash", "command": "pwd"},
        ])

    def test_codex_tool_uses_count_each_item_once_even_if_unfinished(self):
        snapshot = '"id":"item_0","type":"mcp_tool_call","server":"rust-use","tool":"snapshot"'
        lines = [
            f'{{"type":"item.started","item":{{{snapshot}}}}}',
            f'{{"type":"item.completed","item":{{{snapshot}}}}}',
            '{"type":"item.completed","item":{"id":"item_1","type":"mcp_tool_call",'
            '"server":"rust-use","tool":"act"}}',
            '{"type":"item.started","item":{"id":"item_2","type":"command_execution","command":"pwd"}}',
            '{"type":"item.completed","item":{"id":"item_3","type":"agent_message","text":"e2e4"}}',
            '{"type":"item.started"',
        ]
        self.assertEqual(referee.parse_tools("sol", lines), [
            {"name": "snapshot"}, {"name": "act"}, {"name": "command_execution", "command": "pwd"},
        ])

    def test_model_command_lines(self):
        work = referee.OUT / "example work"
        config = referee.OUT / "mcp.json"
        rng = random.Random(17)
        self.assertEqual(referee.player_command("opus", "prompt", work, config, rng), [
            "claude", "-p", "prompt", "--model", "opus", "--output-format", "stream-json",
            "--verbose", "--no-session-persistence", "--setting-sources", "",
            "--strict-mcp-config", "--mcp-config", str(config), "--tools", "",
            "--allowedTools", "mcp__rust-use__*",
        ])
        self.assertEqual(referee.player_command("sol", "prompt", work, config, rng), [
            "codex", "exec", "-m", "gpt-6.2-sol", "--ignore-user-config", "-s", "read-only",
            "-c", f'mcp_servers.rust-use.command="{referee.ROOT / "target/debug/rust-use"}"',
            "-c", 'mcp_servers.rust-use.args=["--app","chess","mcp"]',
            "-c", 'mcp_servers.rust-use.default_tools_approval_mode="approve"',
            "--skip-git-repo-check", "--ephemeral", "--json", "-C", str(work), "prompt",
        ])

    def test_clock_text(self):
        for ms, expected in ((0, "0:00"), (999, "0:00"), (61_099, "1:01"), (600_000, "10:00")):
            with self.subTest(ms=ms):
                self.assertEqual(referee.clock_text(ms), expected)

    def test_pgn_contains_san_result_and_time_control(self):
        output = self.workspace() / "match.pgn"
        match = {
            "players": {"w": {"name": "Claude Opus 5.5"}, "b": {"name": "GPT-6.2 Sol"}},
            "time_control": {"initial_seconds": 600, "increment_seconds": 5},
            "result": "1/2-1/2",
            "plies": [{"san": move} for move in ("e4", "e5", "Nf3", "Nc6")],
        }
        referee.write_pgn(output, match)
        self.assertEqual(output.read_text(), (
            '[Event "rust-use match"]\n[White "Claude Opus 5.5"]\n[Black "GPT-6.2 Sol"]\n'
            '[Result "1/2-1/2"]\n[TimeControl "600+5"]\n\n1. e4 e5 2. Nf3 Nc6 1/2-1/2\n'
        ))
        match["time_control"]["increment_seconds"] = 0
        referee.write_pgn(output, match)
        self.assertIn('[TimeControl "600"]', output.read_text())

    def test_end_conditions(self):
        self.assertIsNone(referee.end_condition(AFTER, 1))
        self.assertEqual(referee.end_condition(TWO_PLIES, 1).text, "½-½ move limit")
        for status in ("stalemate", "draw", "checkmate"):
            with self.subTest(status=status):
                position = referee.Position(E4, "b", "e2e4", status)
                expected = "1-0 Black checkmated" if status == "checkmate" else f"½-½ {status}"
                self.assertEqual(referee.end_condition(position, 80).text, expected)
        self.assertEqual(referee.end_condition(AFTER, 80, flagged="w").text, "0-1 White lost on time")
        self.assertEqual(
            referee.end_condition(AFTER, 80, forfeited="b").text,
            "1-0 Black forfeits (no legal move played)",
        )

    def test_validation_uses_snapshot_and_exactly_one_added_ply(self):
        cli = referee.ChessCli()
        with patch.object(cli, "request", return_value=(
            f'rev 8\n@1 board "Chess board" ="{E4}" turn=b last=e2e4 !undo\n'
        )) as request:
            self.assertEqual(cli.position(), AFTER)
            request.assert_called_once_with("snapshot")
        self.assertIsNone(referee.validate_turn(BEFORE, AFTER, [], ["e4"]))
        self.assertIsNone(referee.validate_turn(AFTER, TWO_PLIES, ["e4"], ["e4", "e5"]))
        self.assertIn("No legal move", referee.validate_turn(BEFORE, BEFORE, [], []))
        self.assertIn("More than one ply", referee.validate_turn(BEFORE, TWO_PLIES, [], ["e4", "e5"]))
        self.assertIn("changed", referee.validate_turn(AFTER, TWO_PLIES, ["d4"], ["e4", "e5"]))
        self.assertIn("did not advance", referee.validate_turn(BEFORE, TWO_PLIES, [], ["e5"]))

    def test_random_uses_only_the_cli_legal_list(self):
        cli = Mock(spec=referee.ChessCli)
        cli.call.return_value = subprocess.CompletedProcess(
            [], 1, "err 1 board move a1a1: illegal move a1a1 (legal: e2e4 d2d4)\nrev 5\n", "",
        )
        with (
            patch.object(referee, "ChessCli", return_value=cli),
            patch.object(referee.time, "sleep") as sleep,
            patch("builtins.print"),
        ):
            referee.random_turn(17)
        cli.call.assert_called_once_with("--app", "chess", "act", "board move a1a1")
        cli.act.assert_called_once_with("board move d2d4")
        self.assertTrue(0.3 <= sleep.call_args.args[0] <= 1.5)

    def test_retry_undoes_extra_moves_keeps_the_clock_and_awards_increment(self):
        output = self.workspace()
        cli = Mock(spec=referee.ChessCli)
        cli.env = {}
        cli.position.side_effect = [BEFORE, TWO_PLIES, BEFORE, AFTER, TWO_PLIES]
        cli.moves.side_effect = [["e4", "e5"], [], ["e4"], ["e4", "e5"]]
        cli.referee.return_value = '{"white_ms":0,"black_ms":0}'
        options = referee.parse_args(["--minutes", "1", "--max-moves", "1", "--increment", "5"])
        now = 100.0
        deadlines = []
        work_dirs = []
        logs = [
            b'{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__rust-use__snapshot"}]}}\n'
            b'{"type":"interrupted',
            b'{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__rust-use__snapshot"},'
            b'{"type":"tool_use","name":"mcp__rust-use__act"}]}}\n'
            b'{"type":"result","usage":{"input_tokens":12,"output_tokens":5},"total_cost_usd":0.01}\n',
            b'{"type":"item.completed","item":{"id":"item_0","type":"mcp_tool_call",'
            b'"server":"rust-use","tool":"act"}}\n'
            b'{"type":"turn.completed","usage":{"input_tokens":22,"cached_input_tokens":15,'
            b'"output_tokens":4,"reasoning_output_tokens":3}}\n',
        ]

        def attempt(_env, deadline, command, work, raw):
            nonlocal now
            self.assertEqual(list(work.iterdir()), [])
            self.assertTrue(all(not path.exists() for path in work_dirs))
            work_dirs.append(work.parent)
            if command[0] == "claude":
                config = Path(command[command.index("--mcp-config") + 1])
                self.assertEqual(json.loads(config.read_text()), {"mcpServers": {"rust-use": {
                    "command": str(referee.ROOT / "target/debug/rust-use"), "args": ["--app", "chess", "mcp"],
                }}})
            raw.write_bytes(logs[len(deadlines)])
            deadlines.append(deadline)
            now += 1 if len(deadlines) <= 2 else 0.5
            return 0

        with (
            patch.object(referee, "run_attempt", side_effect=attempt),
            patch.object(referee.time, "monotonic", side_effect=lambda: now),
        ):
            match = referee.play_match(cli, options, {"w": "opus", "b": "sol"}, output, output)

        self.assertEqual(deadlines, [160, 160, 162])
        self.assertNotIn(call("state"), cli.referee.call_args_list)
        self.assertEqual(cli.act.call_args_list, [call("board undo"), call("board undo")])
        clock_commands = [
            entry for entry in cli.referee.call_args_list
            if entry.args[0] in ("start", "stop", "clock")
        ]
        self.assertEqual(clock_commands, [
            call("start", "w"), call("stop"), call("clock", 63_000, 60_000),
            call("start", "b"), call("stop"), call("clock", 63_000, 64_500),
        ])
        self.assertEqual(match["plies"][0]["attempts"], 2)
        self.assertEqual(match["totals"]["w"]["failed_attempts"], 1)
        self.assertEqual(match["totals"]["w"]["think_ms"], 2_000)
        for record in (match["plies"][0], match["totals"]["w"]):
            self.assertEqual((record["input_tokens"], record["output_tokens"], record["tokens"]), (12, 5, 17))
        self.assertEqual(match["plies"][0]["tools"], [
            {"name": "snapshot"}, {"name": "snapshot"}, {"name": "act"},
        ])
        self.assertEqual(match["result_text"], "½-½ move limit")
        self.assertEqual(cli.referee.call_args_list[-2:], [call("status"), call("result", "½-½ move limit")])
        self.assertEqual(list(output.iterdir()), [output / "turns"])
        self.assertEqual((output / "turns/1-w.jsonl").read_bytes(), logs[0] + b"\n" + logs[1])
        self.assertEqual((output / "turns/2-b.jsonl").read_bytes(), logs[2])
        referee.write_outputs(output, match)
        report = (output / "report.md").read_text()
        self.assertIn("**Tools used** — snapshot ×2, act ×1", report)
        self.assertIn("12 input including cache, 5 output", report)
        self.assertIn("22 input including cache, 7 output", report)
        self.assertNotIn("Shell commands", report)

    def test_flag_discards_the_move_and_increment(self):
        output = self.workspace()
        cli = Mock(spec=referee.ChessCli)
        cli.env = {}
        cli.position.side_effect = [BEFORE, AFTER, BEFORE]
        cli.moves.side_effect = [["e4"], []]
        cli.referee.return_value = '{"white_ms":60000,"black_ms":60000}'
        options = referee.parse_args(["--white", "sol", "--black", "random", "--minutes", "1", "--increment", "5"])
        now = 100.0

        event = b'{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"pwd"}}\n'

        def attempt(_env, deadline, _command, _work, raw):
            nonlocal now
            raw.write_bytes(event)
            now = deadline
            return 0

        with (
            patch.object(referee, "run_attempt", side_effect=attempt),
            patch.object(referee.time, "monotonic", side_effect=lambda: now),
        ):
            match = referee.play_match(cli, options, {"w": "sol", "b": "random"}, output, output)

        cli.act.assert_called_once_with("board undo")
        self.assertIn(call("clock", 0, 60_000), cli.referee.call_args_list)
        self.assertEqual(match["plies"], [])
        self.assertEqual(match["result_text"], "0-1 White lost on time")
        self.assertEqual(cli.referee.call_args_list[-2:], [call("status"), call("result", "0-1 White lost on time")])
        self.assertEqual(match["totals"]["w"]["clock_left_ms"], 0)
        self.assertEqual(match["unfinished_turn"]["attempts"], 1)
        self.assertEqual(match["unfinished_turn"]["tools"], [{"name": "command_execution", "command": "pwd"}])
        self.assertEqual((output / "turns/1-w.jsonl").read_bytes(), event)
        referee.write_outputs(output, match)
        report = (output / "report.md").read_text()
        self.assertIn("**Tools used** — command_execution ×1", report)
        self.assertIn('**Shell commands**\n\n      "pwd"', report)
        self.assertIn("unavailable input including cache, unavailable output", report)

    def test_abort_clears_status_before_showing_the_result(self):
        for error, text in (
            (referee.MatchError("board unavailable"), "Match aborted (referee error)"),
            (referee.Interrupted(signal.SIGINT), "Match interrupted"),
        ):
            with self.subTest(result=text):
                cli = Mock(spec=referee.ChessCli)
                with self.assertRaises(type(error)) as raised, referee.show_abort_result(cli):
                    raise error
                self.assertIs(raised.exception, error)
                self.assertEqual(cli.referee.call_args_list, [call("status"), call("result", text)])

    def test_watchdog_waits_only_until_the_local_deadline(self):
        output = self.workspace()
        process = Mock(returncode=-9)
        process.wait.side_effect = subprocess.TimeoutExpired(["player"], 0.5)
        with (
            patch.object(referee, "child", return_value=nullcontext(process)),
            patch.object(referee.time, "monotonic", return_value=100),
        ):
            self.assertEqual(referee.run_attempt(
                {}, 100.5, ["player"], output, output / "stdout.jsonl",
            ), -9)
        process.wait.assert_called_once_with(timeout=0.5)

    def test_referee_cli_authenticates_and_redacts_errors(self):
        token = "private-match-token"
        cli = referee.ChessCli({}, token)
        with patch.object(cli, "call", return_value=subprocess.CompletedProcess(
            [], 1, "", f"rejected raw referee {token} clock",
        )) as invoke:
            with self.assertRaisesRegex(referee.MatchError, r"referee clock.*\[redacted\]") as error:
                cli.referee("clock", 1, 2)
            self.assertNotIn(token, str(error.exception))
            invoke.assert_called_once_with("--app", "chess", "raw", "referee", token, "clock", "1", "2")
        with patch.object(cli, "call", side_effect=subprocess.TimeoutExpired(["referee", token], 3)):
            with self.assertRaisesRegex(referee.MatchError, r"^rust-use referee clock timed out$"):
                cli.referee("clock", 1, 2)

    def test_app_gets_a_fresh_token_and_players_get_a_clean_environment(self):
        output = self.workspace()
        key = referee.REFEREE_TOKEN_ENV
        match = {
            "players": {side: {"name": "Random"} for side in referee.COLORS},
            "result_text": "½-½ move limit", "wall_seconds": 0, "plies": [],
        }
        with (
            patch.dict(referee.os.environ, {key: "old-token"}),
            patch.object(referee, "OUT", output),
            patch.object(referee.secrets, "token_hex", return_value="new-token") as generate,
            patch.object(referee.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")),
            patch.object(referee, "child", return_value=nullcontext(Mock())) as launch,
            patch.object(referee, "wait_for_app"),
            patch.object(referee, "play_match", return_value=match) as play,
            patch.object(referee, "write_outputs"),
            patch("builtins.print"),
        ):
            referee.run(referee.parse_args(["--fake"]))
            self.assertEqual(referee.os.environ[key], "old-token")

        generate.assert_called_once_with(16)
        self.assertEqual(launch.call_args.kwargs["env"][key], "new-token")
        cli = play.call_args.args[0]
        self.assertNotIn(key, cli.env)
        self.assertEqual(cli.referee_token, "new-token")


if __name__ == "__main__":
    unittest.main()
