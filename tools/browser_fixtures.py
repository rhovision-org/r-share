#!/usr/bin/env python3
"""Isolated browser catalogue fixture gate; never reuse a CLI-booked slot."""
import argparse
import json
import os
import subprocess
from pathlib import Path

FIXTURES = Path(".devnet/client-fixtures.json")
CATALOGUE = Path("deployments/catalogue.json")
EVIDENCE = Path(".devnet/browser-fixture-evidence.json")


def run_cli(cli, node, *arguments):
    result = subprocess.run([cli, "--node", node, "--json", *arguments],
                            check=True, capture_output=True, text=True)
    reply = json.loads(result.stdout)
    if reply.get("ok") is not True:
        raise ValueError("fixture CLI did not return success")
    return reply


def slot_argument(fixture):
    return json.dumps([{"unitId": fixture["unit_id"], "slots": [fixture["slot_id"]]}])


def probe(cli, node, fixture):
    reply = run_cli(cli, node, "listing", "probe", "--uri", fixture["listing_uri"],
                    "--unit-slots", slot_argument(fixture))
    state = reply["data"][fixture["unit_id"]][fixture["slot_id"]]
    if not isinstance(state, list) or len(state) != 2:
        raise ValueError("unexpected slot state")
    return state, reply["read"]


def validate_separation(previous, fresh, old_state, new_state, catalogue):
    if previous["listing_uri"] == fresh["listing_uri"] or previous["unit_id"] == fresh["unit_id"]:
        raise ValueError("browser catalogue reuses the consumed CLI fixture")
    if old_state[0] != "booked":
        raise ValueError("previous CLI fixture has not been observed booked")
    if new_state[0] != "free" or type(new_state[1]) is not int or new_state[1] < 0:
        raise ValueError("browser fixture is not independently witnessed free")
    listings = [entry for provider in catalogue["providers"] for entry in provider["listings"]]
    if len(listings) != 1 or listings[0]["uri"] != fresh["listing_uri"]:
        raise ValueError("browser catalogue does not point to the distinct fresh fixture")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default="target/debug/rshare-cli")
    parser.add_argument("--consume-fixture", action="store_true",
                        help="focused browser qualification only: reproduce CLI booking on a synthetic fixture")
    args = parser.parse_args()
    node = os.environ.get("RSHARE_NODE", "http://localhost:40403")
    if node not in {"http://localhost:40403", "http://127.0.0.1:40403"}:
        raise ValueError("browser fixtures require an isolated loopback devnet")
    previous = json.loads(FIXTURES.read_text())
    if args.consume_fixture:
        state, _ = probe(args.cli, node, previous)
        if state[0] != "free":
            raise ValueError("focused reproducer requires a fresh synthetic CLI fixture")
        receipt = run_cli(args.cli, node, "--key", previous["guest_key"], "book",
                          "--listing", previous["listing_uri"],
                          "--unit-slots", slot_argument(previous))
        if receipt["data"]["deploy"]["finalized"] is not True:
            raise ValueError("focused fixture booking lacks finalized receipt")
    old_state, old_read = probe(args.cli, node, previous)
    if old_state[0] != "booked":
        raise ValueError("prior expected CLI consumption was not witnessed")
    run_cli(args.cli, node, "devnet", "fixtures")
    fresh = json.loads(FIXTURES.read_text())
    new_state, new_read = probe(args.cli, node, fresh)
    catalogue = json.loads(CATALOGUE.read_text())
    validate_separation(previous, fresh, old_state, new_state, catalogue)
    EVIDENCE.write_text(json.dumps({
        "consumed": {"listing_uri": previous["listing_uri"], "unit_id": previous["unit_id"],
                     "slot_id": previous["slot_id"], "state": old_state, "read": old_read},
        "browser": {"listing_uri": fresh["listing_uri"], "unit_id": fresh["unit_id"],
                    "slot_id": fresh["slot_id"], "state": new_state, "read": new_read},
    }, indent=2) + "\n")
    print("distinct consumed and free browser fixtures verified")


if __name__ == "__main__":
    main()
