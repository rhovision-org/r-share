"""Resolve the r-sure checkout and its devnet files.

The default is a sibling checkout named ``RSure``. ``RSURE_DIR`` overrides it. Every reader
goes through this module so a fork or CI checkout needs no symlink.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_SURE = ROOT.parent / "RSure"


def sure_dir() -> Path:
    value = os.environ.get("RSURE_DIR")
    return Path(value).expanduser().resolve() if value else DEFAULT_SURE.resolve()


def keys_path() -> Path:
    return sure_dir() / ".devnet" / "keys.json"


def state_path() -> Path:
    return sure_dir() / ".devnet" / "rsure-install.json"


def manifest_path() -> Path:
    return sure_dir() / "deployments" / "devnet.json"


def _configured(value: str | None, default: Path) -> Path:
    if os.environ.get("RSURE_DIR") or not value:
        return default
    path = Path(value).expanduser()
    return path.resolve() if path.is_absolute() else (ROOT / path).resolve()


def configured_manifest(value: str | None = None) -> Path:
    return _configured(value, manifest_path())


def configured_state(value: str | None = None) -> Path:
    return _configured(value, state_path())


def configured_rcash_root() -> str | None:
    """The r-cash Root the r-sure checkout is configured against.

    Both projects must pay into the same r-cash account space. A missing r-sure checkout
    or config is not an error here; the installer reports the concrete failure.
    """
    config = sure_dir() / "configs" / "devnet.json"
    if not config.is_file():
        return None
    try:
        value = json.loads(config.read_text()).get("rcash_manifest")
    except (OSError, ValueError):
        return None
    if not value:
        return None
    path = Path(value).expanduser()
    manifest = path.resolve() if path.is_absolute() else (sure_dir() / path).resolve()
    if not manifest.is_file():
        return None
    try:
        return json.loads(manifest.read_text()).get("root_uri")
    except (OSError, ValueError):
        return None
