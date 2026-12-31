#!/usr/bin/env python3
"""Reject a fresh CI r-cash key file unless every expected faucet call succeeded.

The pinned r-cash keygen returns zero even when its faucet fails. This checks its
recorded acceptance flags, not finalized balances; the existing behavioural
suite remains the settlement gate. Never emit key material.
"""
import json
import sys
from pathlib import Path

# DEFAULT_NAMES in the pinned r-cash tools/keygen.py; deployer is pre-funded.
EXPECTED = {
    "reporter1", "reporter2", "reporter3", "admin1", "admin2", "admin3",
    "sponsor", "sender", "business", "recipient", "ramp",
    # Explicit actors required by ci's behavioural suites; never real network keys.
    "key12", "key21", "pause-provider",
    "lifecycle-provider", "lifecycle-guest",
    "claims-provider", "claims-guest",
    "events-provider", "events-guest",
}


def missing_receipts(keys):
    if not isinstance(keys, dict):
        raise ValueError("key file is not an object")
    names = EXPECTED | (set(keys) - {"deployer"})
    return sorted(name for name in names
                  if not isinstance(keys.get(name), dict)
                  or keys[name].get("funded") is not True)


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--names"]:
        print(",".join(sorted(EXPECTED)))
        return 0
    if len(argv) != 1:
        print("usage: check_faucet_receipts.py KEYS_FILE", file=sys.stderr)
        return 2
    try:
        keys = json.loads(Path(argv[0]).read_text())
        missing = missing_receipts(keys)
    except (OSError, ValueError):
        print("faucet receipts: missing or invalid key file", file=sys.stderr)
        return 1
    if missing:
        # Names from untrusted input are not printed; no secrets or addresses.
        print(f"faucet receipts: {len(missing)} missing/failed funding receipts", file=sys.stderr)
        return 1
    print("faucet receipts: all expected recipients acknowledged")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
