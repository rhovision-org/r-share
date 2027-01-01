"""Partition only the ordinary devnet suites. Every group gets its own genesis."""
from collections import Counter
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "harness"))
from run_suites import DEFAULT  # noqa: E402

GROUPS = {
    "allocation": "admin admin_keys allocator behavior bond_refusals booking",
    "conservation": "conservation cover_disabled",
    "listings": "cell_liveness claims guestbook hold_deposit lifecycle listing",
    "events": "cutoffs event_timing events factory_auth generality provider provider_index",
    "settlement": "no_show_contest pause pause_scope payments pricing reset_safety root settle_release",
}


def plan():
    groups = {name: raw.split() for name, raw in GROUPS.items()}
    selected = Counter(item for batch in groups.values() for item in batch)
    if (len(DEFAULT) != 29 or len(selected) != len(DEFAULT)
            or selected != Counter(DEFAULT) or not all(groups.values())):
        raise ValueError("devnet groups must partition all 29 safe suites exactly once")
    return groups


if __name__ == "__main__":
    groups = plan()
    if sys.argv[1:] == ["--matrix"]:
        print(json.dumps([*groups, "clients"]))
    elif len(sys.argv) == 2 and sys.argv[1] in groups:
        print(",".join(groups[sys.argv[1]]))
    else:
        raise SystemExit("expected --matrix or a known suite group")
