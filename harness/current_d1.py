"""Current-D1 disposable harness adapter; no legacy signing or provisional success."""

from __future__ import annotations

import hashlib
import hmac
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

LOOPBACK = "http://127.0.0.1:40403"


class QualificationError(RuntimeError):
    pass


def identity_from_file(path: Path, *, node: str, shard: str) -> dict:
    if node != LOOPBACK:
        raise QualificationError("current D-1 qualifier requires exact loopback endpoint")
    try:
        pin = json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise QualificationError("reviewed local chain identity missing or invalid") from error
    if not isinstance(pin, dict):
        raise QualificationError("reviewed local chain identity must be an object")
    network = pin.get("networkId")
    genesis = pin.get("genesisBlockHash")
    if (not isinstance(network, str) or not network.strip() or network.strip() != network
            or not isinstance(pin.get("shardId"), str) or pin["shardId"] != shard
            or not isinstance(genesis, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", genesis)):
        raise QualificationError("reviewed local network, shard or genesis missing/mismatched")
    return {"networkId": network, "shardId": shard, "genesisBlockHash": genesis.lower()}


def verified_result(receipt, pin: dict) -> tuple[str, list]:
    """Promote a raw result only from verified, nonerrored exact-chain inclusion."""
    if not isinstance(receipt, dict):
        raise QualificationError("current D-1 CLI returned no receipt object")
    inclusion = receipt.get("inclusion")
    # Preserve actual replay errors, including actor phlo precharge errors.
    if "error" not in receipt or receipt.get("status") != "processedWithSuccess" or receipt.get("error") is not None:
        detail = receipt.get("error") or (inclusion.get("systemDeployError")
                  if isinstance(inclusion, dict) else None) or receipt.get("status")
        raise QualificationError(f"deploy errored or unsettled: {detail}")
    if (receipt.get("verified") is not True or receipt.get("finalized") is not True
            or not isinstance(inclusion, dict)):
        raise QualificationError("missing verified finalized inclusion")
    if inclusion.get("errored") is not False:
        raise QualificationError(f"deploy errored: {inclusion.get('systemDeployError')}")
    genesis = inclusion.get("genesisHash")
    block = inclusion.get("blockHash")
    height = inclusion.get("blockNumber")
    if (not isinstance(genesis, str) or genesis.lower() != pin["genesisBlockHash"]
            or inclusion.get("shardId") != pin["shardId"]):
        raise QualificationError("inclusion chain identity mismatch")
    if (not isinstance(block, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", block)
            or receipt.get("blockHash") != block or type(height) is not int or height < 0):
        raise QualificationError("invalid or contradictory verified inclusion block")
    deploy_id = receipt.get("deployId")
    result = receipt.get("result")
    if (not isinstance(deploy_id, str) or not re.fullmatch(r"[0-9a-fA-F]+", deploy_id)
            or len(deploy_id) % 2 or not isinstance(result, list)):
        raise QualificationError("verified receipt lacks deploy id or raw Rho result array")
    return deploy_id, result


def alias_for_secret(keys: Path, secret: str) -> str:
    try:
        records = json.loads(keys.read_text())
    except (OSError, ValueError) as error:
        raise QualificationError("synthetic key file unavailable") from error
    if not isinstance(records, dict) or not isinstance(secret, str):
        raise QualificationError("invalid synthetic key mapping")
    aliases = [name for name, record in records.items()
               if isinstance(record, dict) and isinstance(record.get("secret"), str)
               and hmac.compare_digest(record["secret"], secret)]
    if len(aliases) != 1:
        raise QualificationError("synthetic key alias is absent or ambiguous")
    return aliases[0]


def deploy_verified(term: str, secret: str, *, node: str, shard: str, keys: Path,
                    phlo_limit: int, phlo_price: int, valid_after=None):
    if valid_after is not None:
        raise QualificationError("explicit legacy anchor unsupported by current D-1 qualifier")
    identity_path = os.environ.get("RSHARE_D1_IDENTITY")
    binary = os.environ.get("RSHARE_D1_RCASH")
    evidence = os.environ.get("RSHARE_D1_EVIDENCE")
    if not identity_path or not binary or not evidence:
        raise QualificationError("current D-1 qualifier requires reviewed identity, exact CLI and evidence path")
    evidence_path = Path(evidence)
    if not evidence_path.is_absolute() or not evidence_path.parent.is_dir():
        raise QualificationError("current D-1 evidence path must be absolute with an existing directory")
    pin = identity_from_file(Path(identity_path), node=node, shard=shard)
    executable = Path(binary)
    if not executable.is_absolute() or not executable.is_file() or not os.access(executable, os.X_OK):
        raise QualificationError("exact current rcash CLI unavailable")
    alias = alias_for_secret(keys, secret)
    with tempfile.TemporaryDirectory(prefix="rshare-d1-term-") as directory:
        path = Path(directory) / "term.rho"
        path.write_text(term)
        command = [
            str(executable), "--node", node, "--no-hostlist", "--network-id", pin["networkId"],
            "--shard-id", pin["shardId"], "--genesis-hash", pin["genesisBlockHash"],
            "--keys", str(keys.resolve()), "--key", alias, "--phlo-limit", str(phlo_limit),
            "--phlo-price", str(phlo_price), "--poll-timeout-secs", "120",
            "--json", "deploy", str(path),
        ]
        # The shared SDK has a bounded 120 s processed poll and 120 s finality poll;
        # the process limit covers both without repeating the signed deploy.
        try:
            run = subprocess.run(command, text=True, capture_output=True, timeout=270)
        except subprocess.TimeoutExpired as error:
            raise QualificationError("current D-1 CLI timed out; no automatic resubmission") from error
    try:
        receipt = json.loads(run.stdout)
    except ValueError as error:
        # No command, key file contents or key material is logged.
        detail = (run.stderr or "").strip()[-1000:]
        raise QualificationError(f"current D-1 CLI failed ({run.returncode}): {detail}") from error
    result = verified_result(receipt, pin)
    if run.returncode != 0:
        raise QualificationError(f"current D-1 CLI exited {run.returncode} despite receipt")
    inclusion = receipt["inclusion"]
    witness = {
        "networkId": pin["networkId"], "shardId": inclusion["shardId"],
        "genesisHash": inclusion["genesisHash"], "deployId": result[0],
        "blockHash": inclusion["blockHash"], "blockNumber": inclusion["blockNumber"],
        "verified": True, "finalized": True,
        "resultSha256": hashlib.sha256(json.dumps(result[1], sort_keys=True,
                                                  separators=(",", ":")).encode()).hexdigest(),
        "termSha256": hashlib.sha256(term.encode()).hexdigest(),
    }
    # Each line is one bounded atomic append, including concurrent race-suite writers.
    encoded = (json.dumps(witness, sort_keys=True) + "\n").encode()
    try:
        fd = os.open(evidence_path, os.O_CREAT | os.O_APPEND | os.O_WRONLY, 0o600)
        try:
            if os.write(fd, encoded) != len(encoded):
                raise QualificationError("incomplete receipt evidence write")
        finally:
            os.close(fd)
    except OSError as error:
        raise QualificationError("failed to retain verified receipt evidence") from error
    return result
