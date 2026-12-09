#!/usr/bin/env python3
"""Render and deploy the r-share terms in order.

The r-cash Root URI and platform owner are read from configs/rcash.json and the r-cash
devnet manifest. `--dry-run` renders only, so static checks can parse the rendered terms
without a node.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "harness"))

sys.path.insert(0, str(ROOT / "tools"))
import deploy as node  # noqa: E402
import preflight  # noqa: E402
from minify_rho import minify  # noqa: E402
from profiles import COVER_KEYS, COVER_DEMO_TERMS, DEFAULT_PROFILE, PROFILES  # noqa: E402
from rcash_paths import configured_manifest  # noqa: E402
import sure_paths  # noqa: E402

SAFE_ORDER = PROFILES["safe"]
COVER_ORDER = PROFILES["cover-demo"]
ORDER = COVER_ORDER  # compatibility for older tools; profile selection is authoritative


def load_json(path: Path) -> dict:
    if not path.is_file():
        raise SystemExit(f"install: missing {path}")
    return json.loads(path.read_text())


def chain_pin() -> dict | None:
    """The identity a client must see before signing for this install.

    `/api/v1/shards` does not report a per-shard genesis at the pinned node revisions, so
    the height-zero block is authoritative. The pin is omitted rather than guessed when
    the node cannot report a complete identity.
    """
    try:
        status = node.http_json("GET", f"{node.NODE}/api/v1/status")
        blocks = node.http_json("GET", f"{node.NODE}/api/blocks/0/0")
    except Exception as error:  # noqa: BLE001 - a pin is optional
        print(f"install: could not probe chain identity: {error}")
        return None
    genesis = next(
        (row for row in blocks if row.get("blockNumber") == 0), None
    ) if isinstance(blocks, list) else None
    if not genesis or not genesis.get("blockHash"):
        print("install: no height-zero block; omitting the chain pin")
        return None
    pin = {
        "network_id": status.get("networkId"),
        "shard_id": status.get("shardId") or genesis.get("shardId"),
        "genesis_block_hash": genesis["blockHash"],
        "node_version": (status.get("version") or {}).get("node"),
    }
    pin = {key: value for key, value in pin.items() if value}
    if "shard_id" not in pin or "genesis_block_hash" not in pin:
        print("install: chain identity is incomplete; omitting the pin")
        return None
    return pin


def render(text: str, values: dict[str, str]) -> str:
    for key, value in values.items():
        text = text.replace(key, value)
    return text


def decode(value):
    if isinstance(value, list):
        return [decode(item) for item in value]
    if isinstance(value, dict):
        if "ExprString" in value:
            return value["ExprString"]["data"]
        if "ExprUri" in value:
            return value["ExprUri"]["data"]
        if "ExprInt" in value:
            return int(value["ExprInt"]["data"])
        if "ExprBool" in value:
            return bool(value["ExprBool"]["data"])
        if "ExprTuple" in value:
            return tuple(decode(item) for item in value["ExprTuple"]["data"])
        if "ExprList" in value:
            return [decode(item) for item in value["ExprList"]["data"]]
        if "ExprSet" in value:
            return [decode(item) for item in value["ExprSet"]["data"]]
        if "ExprByteArray" in value:
            return bytes.fromhex(value["ExprByteArray"]["data"])
        return {key: decode(item) for key, item in value.items()}
    return value


def find_uri(value) -> str | None:
    if isinstance(value, str):
        return value if value.startswith("rho:id:") else None
    if isinstance(value, (list, tuple)):
        for item in value:
            found = find_uri(item)
            if found:
                return found
    if isinstance(value, dict):
        for item in value.values():
            found = find_uri(item)
            if found:
                return found
    return None


def admin_literal(keys: dict, dev_single_key: bool) -> str:
    names = ["admin1", "admin2", "admin3"]
    picked = [keys[name]["public"] for name in names if name in keys]
    distinct = list(dict.fromkeys(picked))
    if len(distinct) < 3:
        if not dev_single_key:
            raise SystemExit(
                "install: need admin1, admin2 and admin3 with distinct keys; "
                "pass --dev-single-key only on a throwaway devnet"
            )
        distinct = [keys["deployer"]["public"]] * 3
    return "[" + ", ".join(f'"{key}".hexToBytes()' for key in distinct[:3]) + "]"


def verify_rcash(root_uri: str, required: list[str]) -> None:
    """Fail closed before a partial install when r-cash is missing a component."""
    sys.path.insert(0, str(ROOT / "harness"))
    import actors
    missing = []
    for key in required:
        try:
            reply = actors.invoke(root_uri, "resolve", f'"{key}", 1')
            if not (isinstance(reply, tuple) and reply[0] is True):
                missing.append(key)
        except Exception:
            missing.append(key)
    if missing:
        raise SystemExit(f"install: r-cash not ready: missing {missing}")


def verify_sure(sure_root: str, required: list[str], min_version: int,
                rcash_root: str, assets: list[str]) -> None:
    """Fail closed before a partial install when r-sure is missing or mismatched."""
    sys.path.insert(0, str(ROOT / "harness"))
    import actors
    missing = []
    for key in required:
        try:
            reply = actors.invoke(sure_root, "resolve", f'"{key}", {min_version}')
            if not (isinstance(reply, tuple) and reply[0] is True):
                missing.append(key)
        except Exception:
            missing.append(key)
    if missing:
        raise SystemExit(f"install: r-sure not ready: missing {missing}")

    sure_rcash = sure_paths.configured_rcash_root()
    if not sure_rcash:
        raise SystemExit(
            "install: cannot read the r-sure r-cash Root; "
            f"expected {sure_paths.sure_dir() / 'configs' / 'devnet.json'}"
        )
    if sure_rcash != rcash_root:
        raise SystemExit(
            "install: r-sure and r-share point at different r-cash Roots: "
            f"{sure_rcash} != {rcash_root}"
        )

    try:
        reply = actors.invoke(sure_root, "resolve", f'"component:payments", {min_version}')
        pay_uri = reply[1] if isinstance(reply, tuple) and reply[0] is True else None
    except Exception:
        pay_uri = None
    if not pay_uri:
        raise SystemExit("install: r-sure has no component:payments")
    for asset in assets:
        try:
            reply = actors.invoke(pay_uri, "issuer", f'"{asset}"')
            if not (isinstance(reply, tuple) and reply[0] is True):
                raise SystemExit(f"install: r-sure refuses asset {asset}")
        except SystemExit:
            raise
        except Exception:
            raise SystemExit(f"install: r-sure has no issuer for asset {asset}")
    print(f"install: r-sure verified ({len(required)} components, asset {assets})")


def verify_profile(profile: str) -> None:
    """Fail closed on a partial cover install."""
    sys.path.insert(0, str(ROOT / "harness"))
    import actors
    present = []
    for key in COVER_KEYS:
        try:
            actors.resolve(key)
            present.append(True)
        except Exception:
            present.append(False)
    if profile == DEFAULT_PROFILE:
        if any(present):
            raise SystemExit("install: safe profile has cover components installed")
    elif not all(present):
        missing = [key for key, ok in zip(COVER_KEYS, present) if not ok]
        raise SystemExit(f"install: cover-demo profile is incomplete: missing {missing}")
    for key in ("component:hold-deposit", "component:sure-adapter"):
        try:
            actors.resolve(key)
        except Exception:
            raise SystemExit(f"install: profile is incomplete: missing {key}")
    print(f"install: profile {profile} verified ({sum(present)}/{len(COVER_KEYS)} cover keys)")


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--node", default=None)
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--dev-single-key", action="store_true",
                    help="allow a 2-of-3 set built from one devnet key (never for production)")
    ap.add_argument("--profile", choices=sorted(PROFILES), default=DEFAULT_PROFILE,
                    help="install profile; safe is the default")
    ap.add_argument("--experimental-cover", action="store_true",
                    help="alias for --profile cover-demo")
    args = ap.parse_args(argv)
    if args.experimental_cover:
        args.profile = "cover-demo"
    order = PROFILES[args.profile]

    if args.node:
        node.NODE = args.node

    if not args.dry_run and not preflight.require_devnet("install"):
        return 2

    cfg = load_json(ROOT / "configs" / "devnet.json")
    rcash = load_json(ROOT / "configs" / "rcash.json")
    sure = load_json(ROOT / "configs" / "sure.json")
    if args.dry_run and not node.keys_path().is_file():
        keys = {
            "deployer": {"address": "1111dryrun",
                         "public": "02" + "11" * 32,
                         "secret": "00" * 32},
            "admin1": {"public": "02" + "22" * 32},
            "admin2": {"public": "02" + "33" * 32},
            "admin3": {"public": "02" + "44" * 32},
        }
    else:
        keys = node.load_keys()
    if "deployer" not in keys:
        raise SystemExit("install: keys file has no deployer key")

    rcash_manifest = configured_manifest(
        cfg.get("rcash_manifest", rcash["root_manifest_path"]))
    if rcash_manifest.is_file():
        rcash_root = load_json(rcash_manifest)["root_uri"]
    elif args.dry_run:
        rcash_root = "rho:id:dryrun-rcash"
    else:
        raise SystemExit(f"install: missing r-cash manifest {rcash_manifest}; "
                         "run `make rcash-install` first")

    if not args.dry_run:
        verify_rcash(
            rcash_root,
            rcash.get("required_components", [
                "component:account-factory",
                "component:asset-resolver",
                "component:clock",
            ]),
        )

    sure_manifest = sure_paths.configured_manifest(
        cfg.get("sure_manifest", sure["root_manifest_path"]))
    if sure_manifest.is_file():
        sure_root = load_json(sure_manifest)["root_uri"]
    elif args.dry_run:
        sure_root = "rho:id:dryrun-sure"
    else:
        raise SystemExit(f"install: missing r-sure manifest {sure_manifest}; "
                         "run `make sure-install` first")

    if not args.dry_run:
        verify_sure(
            sure_root,
            sure.get("required_components", []),
            sure.get("min_version", 1),
            rcash_root,
            sure.get("assets", ["REV"]),
        )

    common = {
        "__ADMINS__": admin_literal(keys, args.dev_single_key),
        "__THRESHOLD__": "2",
        "__RCASH_ROOT_URI__": rcash_root,
        "__SURE_ROOT_URI__": sure_root,
        "__PLATFORM_OWNER__": keys["deployer"]["address"],
    }

    build = ROOT / "contracts" / "build"
    rendered_dir = ROOT / ".devnet" / "rendered"
    rendered_dir.mkdir(parents=True, exist_ok=True)
    if args.dry_run:
        for stale in rendered_dir.glob("*.rho"):
            if stale.name not in order:
                stale.unlink()
    state: dict[str, str] = {}
    root_uri = "rho:id:dryrun" if args.dry_run else None
    secret = keys["deployer"]["secret"]

    for name in order:
        source = build / name
        if not source.is_file():
            raise SystemExit(f"install: missing {source}; run `make build`")
        values = dict(common)
        values["__ROOT_URI__"] = root_uri or "rho:id:pending"
        rendered = render(source.read_text(), values)
        (rendered_dir / name).write_text(rendered)
        term = minify(rendered)
        if len(term.encode()) > 65536:
            raise SystemExit(
                f"install: {name} is {len(term.encode())} bytes after minification; "
                "the node parses at most 65536"
            )

        if args.dry_run:
            print(f"install: rendered {name} ({len(term.encode())} bytes minified)")
            continue

        deploy_id, result = node.deploy_and_wait(term, secret)
        decoded = decode(result)
        print(f"install: {name} -> {deploy_id}")
        if name == "00_root.rho":
            root_uri = find_uri(decoded)
            if not root_uri:
                raise SystemExit(f"install: could not find root URI in {decoded}")
            state["root_uri"] = root_uri
            print(f"install: root {root_uri}")
        else:
            state.setdefault("components", {})[name] = decoded
            if not find_uri(decoded):
                raise SystemExit(
                    f"install: {name} returned no component URI: {decoded!r}"
                )
            if name == "40_payments.rho":
                pay_uri = find_uri(decoded)
                if not pay_uri:
                    raise SystemExit(f"install: no payments URI in {decoded}")
                ensure = (
                    "new rl(`rho:registry:lookup`), ch, "
                    "dId(`rho:rchain:deployerId`), ret, "
                    "deployId(`rho:rchain:deployId`) in {\n"
                    f"  rl!(`{pay_uri}`, *ch) |\n"
                    "  for (P <- ch) {\n"
                    "    P!(\"ensureAccount\", *dId, *ret) |\n"
                    "    for (@r <- ret) { deployId!(r) }\n"
                    "  }\n"
                    "}\n"
                )
                node.deploy_and_wait(ensure, secret)
                print("install: platform account ensured")

    if not args.dry_run:
        manifest = ROOT / cfg.get("manifest", "deployments/devnet.json")
        manifest.parent.mkdir(parents=True, exist_ok=True)
        state["profile"] = args.profile
        state["experimental"] = args.profile != DEFAULT_PROFILE
        state["install_order"] = order
        state["sure_root_uri"] = sure_root
        chain = chain_pin()
        if chain:
            state["chain"] = chain
        else:
            print("install: WARNING no chain identity pin; writes will not be pinned")
        manifest.write_text(json.dumps({"root_uri": root_uri, **state}, indent=2) + "\n")
        print(f"install: wrote {manifest}")
        verify_profile(args.profile)
        if args.profile != DEFAULT_PROFILE:
            print("install: EXPERIMENTAL cover demo; not insurance, not production-safe")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
