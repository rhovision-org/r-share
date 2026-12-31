import ast
import json
import os
import subprocess
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from harness import preflight
from tools.check_faucet_receipts import EXPECTED, missing_receipts


class BootstrapTests(unittest.TestCase):
    healthy = {"latestBlockNumber": 3, "acceptsDeploys": True}

    def test_health_is_not_finality(self):
        with patch.object(preflight.node, "http_json", side_effect=[self.healthy, {}]):
            self.assertEqual(preflight.devnet_ready(require_finalized=True),
                             (False, "finalized block has no blockHash"))

    def test_finality_refusal(self):
        with patch.object(preflight.node, "http_json", side_effect=[self.healthy, RuntimeError("no fringe")]):
            self.assertFalse(preflight.devnet_ready(require_finalized=True)[0])

    def test_finality_ready(self):
        with patch.object(preflight.node, "http_json", side_effect=[self.healthy, {"blockHash": "test"}]) as request:
            self.assertTrue(preflight.devnet_ready(require_finalized=True)[0])
            self.assertTrue(request.call_args.args[1].endswith("/api/last-finalized-block"))

    def test_pinned_blockinfo_envelope(self):
        response = {"blockInfo": {"blockHash": "test"}, "deploys": []}
        with patch.object(preflight.node, "http_json", side_effect=[self.healthy, response]):
            self.assertTrue(preflight.devnet_ready(require_finalized=True)[0])

    def test_malformed_blockinfo_refuses_even_with_flat_hash(self):
        response = {"blockInfo": None, "blockHash": "should-not-pass"}
        with patch.object(preflight.node, "http_json", side_effect=[self.healthy, response]):
            self.assertFalse(preflight.devnet_ready(require_finalized=True)[0])

    def test_existing_health_gate(self):
        with patch.object(preflight.node, "http_json", return_value=self.healthy) as request:
            self.assertTrue(preflight.devnet_ready()[0])
            self.assertEqual(request.call_count, 1)

    def test_ci_toolchain_isolation_for_parse_and_devnet(self):
        script = Path(__file__).resolve().parents[1] / "tools" / "ci_install_rust.sh"
        with tempfile.TemporaryDirectory() as temp:
            tmp = Path(temp)
            old_home = tmp / "old-toolchain"
            old_home.mkdir()
            marker = old_home / "partial"
            marker.touch()
            fake_bin = tmp / "bin"
            fake_bin.mkdir()
            for command in ("rustup", "cargo"):
                shim = fake_bin / command
                shim.write_text(
                    f"#!{shutil.which('bash')}\n"
                    "printf '%s|%s|%s|%s\\n' \"$0\" \"$RUSTUP_HOME\" "
                    "\"$RUSTUP_TOOLCHAIN\" \"$*\" >> \"$TRACE\"\n"
                    "if [[ $* == 'target list --installed' ]]; then "
                    "echo wasm32-unknown-unknown; fi\n"
                )
                shim.chmod(0o755)
            homes = []
            for mode in ("parse", "devnet"):
                envfile = tmp / f"{mode}.env"
                trace = tmp / f"{mode}.trace"
                env = {**os.environ, "PATH": f"{fake_bin}:{os.environ['PATH']}",
                       "RUNNER_TEMP": str(tmp), "GITHUB_ENV": str(envfile),
                       "TRACE": str(trace), "RUSTUP_HOME": str(old_home)}
                result = subprocess.run(["bash", str(script), mode], env=env,
                                        text=True, capture_output=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                exported = dict(line.split("=", 1) for line in envfile.read_text().splitlines())
                self.assertEqual(exported["RUSTUP_TOOLCHAIN"], "1.95.0")
                home = Path(exported["RUSTUP_HOME"])
                self.assertTrue(home.is_dir())
                self.assertEqual(home.parent, tmp)
                self.assertNotEqual(home, old_home)
                homes.append(home)
                calls = trace.read_text()
                self.assertIn(f"|{home}|1.95.0|toolchain install 1.95.0", calls)
                self.assertIn("--component rustfmt --component clippy", calls)
                self.assertIn("|fmt --version", calls)
                self.assertIn("|clippy --version", calls)
                self.assertEqual("--target wasm32-unknown-unknown" in calls, mode == "devnet")
            self.assertNotEqual(*homes)
            self.assertTrue(marker.exists())

    def test_lifecycle_transcript_schema_matches_unchanged_golden(self):
        root = Path(__file__).resolve().parents[1]
        tree = ast.parse((root / "harness/unit_lifecycle.py").read_text())
        run = next(node for node in tree.body
                   if isinstance(node, ast.FunctionDef) and node.name == "run")
        returns = [node.value for node in ast.walk(run)
                   if isinstance(node, ast.Return) and isinstance(node.value, ast.Dict)]
        self.assertEqual(len(returns), 1)
        keys = {ast.literal_eval(key) for key in returns[0].keys}
        golden = json.loads((root / "harness/scenarios/golden/lifecycle.json").read_text())
        self.assertEqual(keys, set(golden))

    def test_required_behavioural_actors_are_not_optional(self):
        required = {
            "key12", "key21", "pause-provider", "lifecycle-provider", "lifecycle-guest",
            "claims-provider", "claims-guest", "events-provider", "events-guest",
        }
        self.assertTrue(required <= EXPECTED)
        old_defaults = {
            name: {"funded": True} for name in EXPECTED - required
        }
        self.assertEqual(set(missing_receipts(old_defaults)), required)
        full_fresh_file = {name: {"funded": True} for name in EXPECTED}
        self.assertEqual(missing_receipts(full_fresh_file), [])

    def test_funding_is_fail_closed(self):
        self.assertEqual(set(missing_receipts({})), EXPECTED)
        keys = {name: {"funded": True} for name in EXPECTED}
        keys["deployer"] = {}
        self.assertEqual(missing_receipts(keys), [])
        keys["admin1"]["funded"] = 1
        self.assertEqual(missing_receipts(keys), ["admin1"])
        del keys["admin1"]
        self.assertEqual(missing_receipts(keys), ["admin1"])


if __name__ == "__main__":
    unittest.main()
