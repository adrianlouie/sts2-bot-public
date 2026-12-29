"""Read files out of a Godot ``.pck`` pack, in pure Python.

Sits at the start of the offline data flow (game -> extract -> data). The game's rules text is not
in ``sts2.dll``; it is JSON under ``res://localization`` inside ``Slay the Spire 2.pck``.
That JSON is stored uncompressed and unencrypted, so no tool such as GDRE is
needed, only the pack's file directory.

Only GDPC **format 3** (Godot 4.5.x, the game's engine) is supported, because it is the only one
checked against real data. Any other version, and any encryption, raises ``PckError`` so that a
format change after a patch fails loudly instead of returning garbage.

Layout (Godot ``PackedData``, format 3), little endian: ``"GDPC"``, format version, Godot
major/minor/patch, pack flags (bit 0 = encrypted directory, bit 1 = offsets relative to
``file_base``), ``file_base`` (u64), ``dir_offset`` (u64), 16 reserved u32. At ``dir_offset``: file
count (u32), then per file: path length (u32, padded to 4 bytes), path, offset (u64), size (u64),
MD5 (16 bytes), flags (u32, bit 0 = encrypted).
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path

MAGIC = b"GDPC"
SUPPORTED_FORMAT = 3
_FLAG_DIR_ENCRYPTED = 1
_FLAG_REL_FILEBASE = 2
_FILE_ENCRYPTED = 1


class PckError(Exception):
    """The pack is not in a format this reader supports (or is damaged)."""


@dataclass(frozen=True)
class PckEntry:
    """Where one file lives in the pack. ``offset`` is already absolute within the pack file."""

    offset: int
    size: int
    flags: int


def read_pck_index(path: Path) -> dict[str, PckEntry]:
    """Return every file in the pack, keyed by its path without the ``res://`` prefix.

    Raises:
        PckError: Bad magic, a format other than 3, an encrypted directory, or a directory that
            ends before its last entry (a cut-off pack).
        FileNotFoundError: ``path`` does not exist.
    """
    try:
        return _read_index(path)
    except struct.error as error:
        raise PckError(f"{path} is cut off inside its file directory ({error})") from error


def _read_index(path: Path) -> dict[str, PckEntry]:
    """``read_pck_index`` without the ``struct.error`` translation."""
    with path.open("rb") as f:
        header = f.read(40)
        if len(header) < 40 or header[:4] != MAGIC:
            raise PckError(f"{path} is not a Godot pack (bad magic)")
        version, _major, _minor, _patch, flags, file_base, dir_offset = struct.unpack_from(
            "<5IQQ", header, 4
        )
        if version != SUPPORTED_FORMAT:
            raise PckError(f"pack format {version} is not supported (only {SUPPORTED_FORMAT})")
        if flags & _FLAG_DIR_ENCRYPTED:
            raise PckError("pack directory is encrypted")
        base = file_base if flags & _FLAG_REL_FILEBASE else 0

        f.seek(dir_offset)
        (count,) = struct.unpack("<I", f.read(4))
        index: dict[str, PckEntry] = {}
        for _ in range(count):
            (length,) = struct.unpack("<I", f.read(4))
            name = f.read(length).rstrip(b"\0").decode("utf-8")
            offset, size = struct.unpack("<QQ", f.read(16))
            f.read(16)  # MD5; not verified, the pack is local and trusted
            (entry_flags,) = struct.unpack("<I", f.read(4))
            index[name.removeprefix("res://")] = PckEntry(base + offset, size, entry_flags)
    return index


def read_pck_file(path: Path, inner_path: str) -> bytes:
    """Return the bytes of one file inside the pack.

    Raises:
        KeyError: ``inner_path`` is not in the pack.
        PckError: The file is encrypted, or the pack is unsupported.
    """
    entry = read_pck_index(path)[inner_path]
    if entry.flags & _FILE_ENCRYPTED:
        raise PckError(f"{inner_path} is encrypted")
    with path.open("rb") as f:
        f.seek(entry.offset)
        data = f.read(entry.size)
    if len(data) != entry.size:
        raise PckError(f"{inner_path} is truncated in the pack")
    return data
