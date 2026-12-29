"""Read the installed game's version from its `release_info.json`.

Sits at the start of the data flow: every data file, log line, checkpoint and eval result is
tagged with this version (CLAUDE.md, "Patch resilience"), so anything that writes output asks
here first.
"""

import json
from pathlib import Path

DEFAULT_RELEASE_INFO = (
    Path.home()
    / "Library/Application Support/Steam/steamapps/common/Slay the Spire 2"
    / "SlayTheSpire2.app/Contents/Resources/release_info.json"
)


def read_game_version(path: Path = DEFAULT_RELEASE_INFO) -> str:
    """Return the game version string, for example ``"v0.111.1"``.

    Args:
        path: Location of ``release_info.json``. Defaults to the Steam install on macOS.

    Raises:
        FileNotFoundError: The file does not exist (game moved or not installed).
        ValueError: The file has no ``version`` field.
    """
    if not path.is_file():
        raise FileNotFoundError(f"release_info.json not found at {path}")
    version = json.loads(path.read_text()).get("version")
    if not isinstance(version, str) or not version:
        raise ValueError(f"no 'version' field in {path}")
    return version
