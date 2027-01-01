#!/usr/bin/env python3
"""Submit and read Rholang on the local rholo devnet.

Deploys go through the node's own CLI inside `devnet-bootstrap`, so deploy signing is not
reimplemented in Python. Reads use the public HTTP API.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

def _devnet_config() -> dict:
    """Read configs/devnet.json so phlo and endpoint settings are not decorative."""
    path = Path(__file__).resolve().parent.parent / "configs" / "devnet.json"
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return {}


_CFG = _devnet_config()
NODE = os.environ.get("RSHARE_NODE", _CFG.get("node", "http://localhost:40403"))
ADMIN = os.environ.get("RSHARE_ADMIN", _CFG.get("admin_node", "http://localhost:40405"))
CONTAINER = os.environ.get("RSHARE_CONTAINER", "devnet-bootstrap")
SHARD = os.environ.get("RSHARE_SHARD", _CFG.get("shard_id", "/root"))
PHLO_LIMIT = int(os.environ.get("RSHARE_PHLO_LIMIT", _CFG.get("phlo_limit", 4000000)))
PHLO_PRICE = int(os.environ.get("RSHARE_PHLO_PRICE", _CFG.get("phlo_price", 1)))
DEPLOY_RE = re.compile(r"DeployId is:\s*([0-9a-fA-F]+)")


class DevnetError(RuntimeError):
    pass


# Explicit qualification-only mode delegates to the already qualified rail
# transport. Historical devnet mode remains unchanged; no legacy fallback
# is available in the current lane.
def _current_rail():
    if os.environ.get("RSHARE_CURRENT_RAIL") != "1":
        return None
    import importlib.util

    required = {
        "RCASH_NET": "devnet",
        "RCASH_REMOTE": "1",
        "RCASH_REQUIRE_VERIFIED_RECEIPT": "1",
        "RCASH_NODE": "http://127.0.0.1:40403",
        "RCASH_SHARD": "/root",
    }
    if NODE != required["RCASH_NODE"] or SHARD != required["RCASH_SHARD"]:
        raise DevnetError("current qualification requires the disposable loopback node")
    if any(os.environ.get(name) != value for name, value in required.items()):
        raise DevnetError("current qualification requires the verified rail transport")
    if (not re.fullmatch(r"[0-9a-fA-F]{64}", os.environ.get("RCASH_GENESIS", ""))
            or not os.environ.get("RCASH_NETWORK_ID")):
        raise DevnetError("current qualification requires the reviewed synthetic chain identity")
    rail = Path(os.environ["RCASH_DIR"]).resolve()
    sha = subprocess.check_output(["git", "-C", str(rail), "rev-parse", "HEAD"],
                                  text=True).strip()
    if sha != "9bcc2121d438bb205e3d44a0fc3e45a2bac22cf1":
        raise DevnetError(f"current qualification rail revision mismatch: {sha}")
    spec = importlib.util.spec_from_file_location(
        "rshare_current_qualified_rail", rail / "tools" / "deploy.py"
    )
    if spec is None or spec.loader is None:
        raise DevnetError("current qualification transport unavailable")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_CURRENT_RAIL = _current_rail()
if _CURRENT_RAIL is not None:
    # Preserve the qualified transport's error types and original diagnostics.
    DevnetError = _CURRENT_RAIL.DevnetError


def current_pin() -> dict | None:
    if _CURRENT_RAIL is None:
        return None
    return {
        "networkId": os.environ["RCASH_NETWORK_ID"],
        "shardId": SHARD,
        "genesisBlockHash": os.environ["RCASH_GENESIS"],
    }


def deposit_balance_case() -> str:
    """Decode only the ordinary synthetic fixture's documented receipt shape."""
    if _CURRENT_RAIL is None:
        return "(true, balance) => { deployId!([ownerId, balance]) }"
    return ('(true, (actualBrand, balance)) => { '
            'match (actualBrand == revBrand, balance) { '
            '(true, Int) => { if (balance >= 0) { deployId!([ownerId, balance]) } '
            'else { deployId!((false, "invalid branded amount")) } } '
            '_ => { deployId!((false, "invalid branded amount")) } } }')


def http_json(method: str, url: str, body=None, timeout: float = 30.0):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(
        url, data=data, method=method,
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode()
    return json.loads(raw) if raw.strip() else {}


def height() -> int:
    return int(http_json("GET", f"{NODE}/api/v1/status")["latestBlockNumber"])


def docker_exec(args: list[str], input_text: str | None = None,
                timeout: float = 180.0) -> subprocess.CompletedProcess:
    cmd = ["docker", "exec", "-i", CONTAINER, *args]
    return subprocess.run(cmd, input=input_text, text=True, capture_output=True,
                          timeout=timeout)


def write_term(term: str) -> str:
    path = f"/tmp/rshare-{uuid.uuid4().hex}.rho"
    proc = docker_exec(["sh", "-c", f"cat > {path}"], input_text=term)
    if proc.returncode != 0:
        raise DevnetError(f"could not write term: {proc.stderr.strip()}")
    return path


def deploy(term: str, secret: str, phlo_limit: int = PHLO_LIMIT,
           phlo_price: int = PHLO_PRICE, valid_after: int | None = None) -> str:
    if _CURRENT_RAIL is not None:
        raise DevnetError("use verified deploy_and_wait for current qualification")
    vabn = height() if valid_after is None else valid_after
    path = write_term(term)
    proc = docker_exec([
        "rnode", "--grpc-host", "localhost", "deploy",
        "--phlo-limit", str(phlo_limit), "--phlo-price", str(phlo_price),
        "--private-key", secret, "--shard-id", SHARD,
        "--valid-after-block-number", str(vabn), path,
    ])
    out = (proc.stdout or "") + (proc.stderr or "")
    match = DEPLOY_RE.search(out)
    if not match:
        clean = out.split("___ Begin jemalloc statistics ___")[0].strip()
        raise DevnetError(f"deploy failed (rc={proc.returncode}):\n{clean[:3000]}")
    return match.group(1)


def deploy_status(deploy_id: str) -> dict:
    return http_json("GET", f"{NODE}/api/v1/deploy-status/{deploy_id}")


def _variant(doc: dict) -> tuple[str, dict]:
    for key, value in doc.items():
        if key.lower() in ("processedwithsuccess", "processedwitherror", "notprocessed"):
            return key.lower(), value
    return "unknown", {}


def wait_processed(deploy_id: str, timeout: float = 180.0) -> tuple[str, dict]:
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        last = deploy_status(deploy_id)
        variant, payload = _variant(last)
        if variant not in ("notprocessed", "unknown"):
            return variant, payload
        time.sleep(0.5)
    raise DevnetError(f"deploy {deploy_id} not processed within {timeout}s: {last}")


def deploy_result(deploy_id: str, timeout: float = 180.0):
    variant, payload = wait_processed(deploy_id, timeout)
    if variant == "processedwithsuccess":
        return payload.get("deployResult")
    if variant == "processedwitherror":
        raise DevnetError(f"deploy errored: {payload.get('deployError')}")
    raise DevnetError(f"deploy {deploy_id}: {variant} {payload}")


def deploy_and_wait(term: str, secret: str, **kwargs):
    if _CURRENT_RAIL is not None:
        kwargs.setdefault("phlo_limit", PHLO_LIMIT)
        kwargs.setdefault("phlo_price", PHLO_PRICE)
        return _CURRENT_RAIL.deploy_and_wait(term, secret, base=NODE, **kwargs)
    deploy_id = deploy(term, secret, **kwargs)
    return deploy_id, deploy_result(deploy_id)


def deploy_same_block(terms: list[str], secret: str) -> list[str]:
    """Submit several deploys, then force one block so they share a block number."""
    ids = [deploy(term, secret) for term in terms]
    try:
        propose()
    except Exception:
        # The pinned node runs autopropose and may disable the manual endpoint.
        pass
    return ids


def propose() -> dict:
    return http_json("POST", f"{ADMIN}/api/v1/propose", timeout=120.0)


def explore(term: str):
    return http_json("POST", f"{NODE}/api/v1/explore-deploy", body=term)


def faucet(address: str) -> dict:
    if _CURRENT_RAIL is not None:
        return _CURRENT_RAIL.faucet(address, base=NODE)
    return http_json("POST", f"{NODE}/api/v1/faucet", body={"address": address})


def keys_path() -> Path:
    return Path(os.environ.get("RSHARE_KEYS", _CFG.get("keys", ".devnet/keys.json")))


def load_keys() -> dict:
    path = keys_path()
    if not path.is_file():
        raise DevnetError(f"missing {path}; run `make keys`")
    return json.loads(path.read_text())


def secret_for(name: str = "deployer") -> str:
    keys = load_keys()
    if name not in keys:
        raise DevnetError(f"no key named {name} in {keys_path()}")
    return keys[name]["secret"]
