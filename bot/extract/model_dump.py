"""Run ``tools/ModelDump`` (C#) and load its JSON.

The first stage of the offline data flow: the tool reads ``sts2.dll`` by reflection and writes a raw
dump, which each transform (``cards_relics``, ``monsters_encounters``, ``potions_powers``,
``events``) then normalises. Only needs the game *installed*, not
running, and the .NET 9 SDK.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any

from bot.game_version import DEFAULT_RELEASE_INFO

REPO_ROOT = Path(__file__).resolve().parents[2]
TOOL_PROJECT = REPO_ROOT / "tools" / "ModelDump"
# arm64 is the DLL we decompiled and the one this Mac runs.
DEFAULT_DATA_DIR = DEFAULT_RELEASE_INFO.parent / "data_sts2_macos_arm64"


class ModelDumpError(Exception):
    """The C# tool failed; the message carries its output."""


def run_model_dump(data_dir: Path, out: Path) -> dict[str, Any]:
    """Build and run ``ModelDump`` against ``data_dir`` and return the dump it wrote.

    Paths contain spaces (the Steam folder), so arguments go as a list, never a shell string.

    Raises:
        ModelDumpError: The tool exited non-zero (a model failed to load, or the build failed).
    """
    command = [
        "dotnet", "run", "--project", str(TOOL_PROJECT), "-c", "Release", "--",
        "--data-dir", str(data_dir), "--out", str(out),
    ]  # fmt: skip
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise ModelDumpError(
            f"ModelDump failed ({result.returncode}):\n{result.stdout}{result.stderr}"
        )
    return load_model_dump(out)


def load_model_dump(path: Path) -> dict[str, Any]:
    """Load a raw dump written by ``ModelDump``."""
    return json.loads(path.read_text(encoding="utf-8"))
