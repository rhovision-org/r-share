"""Offline negative checks for the exact current D-1 harness receipt gate."""

import copy
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from harness.current_d1 import (
    LOOPBACK, QualificationError, alias_for_secret, deploy_verified, identity_from_file, verified_result,
)


class CurrentD1HarnessTest(unittest.TestCase):
    def setUp(self):
        self.pin = {"networkId": "fixture", "shardId": "/root", "genesisBlockHash": "ab" * 32}
        self.receipt = {
            "deployId": "aa", "status": "processedWithSuccess", "verified": True,
            "finalized": True, "error": None, "blockHash": "cd" * 32,
            "inclusion": {"blockHash": "cd" * 32, "blockNumber": 7,
                          "shardId": "/root", "genesisHash": "ab" * 32, "errored": False,
                          "systemDeployError": None},
            "result": [{"ExprBool": {"data": True}}],
        }

    def test_verified_raw_result_is_preserved(self):
        self.assertEqual(verified_result(self.receipt, self.pin), ("aa", self.receipt["result"]))

    def test_provisional_or_mismatched_receipts_cannot_clear(self):
        changes = [
            ("verified", False), ("finalized", False), ("inclusion", None),
            ("status", "processedWithError"), ("blockHash", "ef" * 32), ("result", None),
        ]
        for field, value in changes:
            with self.subTest(field=field):
                receipt = copy.deepcopy(self.receipt)
                receipt[field] = value
                with self.assertRaises(QualificationError):
                    verified_result(receipt, self.pin)
        for field, value in [
            ("genesisHash", "ef" * 32), ("shardId", "/wrong"), ("errored", True),
            ("blockNumber", True),
        ]:
            with self.subTest(inclusion=field):
                receipt = copy.deepcopy(self.receipt)
                receipt["inclusion"][field] = value
                with self.assertRaises(QualificationError):
                    verified_result(receipt, self.pin)

    def test_current_adapter_passes_alias_and_pin_without_secret_and_retains_witness(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pin_file, keys, binary, evidence = [root / name for name in ("pin", "keys", "rcash", "witness")]
            pin_file.write_text(json.dumps(self.pin))
            keys.write_text(json.dumps({"actor": {"secret": "fixture-only"}}))
            binary.touch()
            binary.chmod(0o700)
            with patch.dict(os.environ, {
                "RSHARE_D1_IDENTITY": str(pin_file), "RSHARE_D1_RCASH": str(binary),
                "RSHARE_D1_EVIDENCE": str(evidence),
            }), patch("harness.current_d1.subprocess.run", return_value=subprocess.CompletedProcess(
                [], 0, stdout=json.dumps(self.receipt), stderr="",
            )) as invoke:
                result = deploy_verified("Nil", "fixture-only", node=LOOPBACK, shard="/root",
                                         keys=keys, phlo_limit=1000000, phlo_price=1)
            self.assertEqual(result, ("aa", self.receipt["result"]))
            command = invoke.call_args.args[0]
            self.assertNotIn("fixture-only", command)
            self.assertEqual(command[command.index("--key") + 1], "actor")
            self.assertEqual(command[command.index("--genesis-hash") + 1], self.pin["genesisBlockHash"])
            witness = json.loads(evidence.read_text())
            self.assertEqual(witness["genesisHash"], self.pin["genesisBlockHash"])
            self.assertEqual(witness["deployId"], "aa")
            self.assertTrue(witness["verified"] and witness["finalized"])

    def test_identity_and_alias_fail_closed(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "fixture.json"
            path.write_text(json.dumps(self.pin))
            self.assertEqual(identity_from_file(path, node=LOOPBACK, shard="/root"), self.pin)
            for node, shard in [("https://example.invalid", "/root"), (LOOPBACK, "/wrong")]:
                with self.assertRaises(QualificationError):
                    identity_from_file(path, node=node, shard=shard)
            path.write_text(json.dumps({"actor": {"secret": "fixture-only"}}))
            self.assertEqual(alias_for_secret(path, "fixture-only"), "actor")
            with self.assertRaises(QualificationError):
                alias_for_secret(path, "missing")
            path.write_text(json.dumps({"a": {"secret": "same"}, "b": {"secret": "same"}}))
            with self.assertRaises(QualificationError):
                alias_for_secret(path, "same")


if __name__ == "__main__":
    unittest.main()
