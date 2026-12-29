"""Build tiny GDPC format-3 packs for tests, so no real game file is needed in CI."""

import struct
from pathlib import Path


def build_pck(
    path: Path,
    files: dict[str, bytes],
    *,
    version: int = 3,
    dir_flags: int = 2,
    file_flags: int = 0,
    magic: bytes = b"GDPC",
) -> None:
    """Write a pack holding ``files`` (inner path -> bytes) to ``path``."""
    file_base = 0x70
    blobs = b""
    entries = []
    for name, data in files.items():
        entries.append((name, len(blobs), len(data)))
        blobs += data
    dir_offset = file_base + len(blobs)
    header = magic + struct.pack("<5IQQ", version, 4, 5, 1, dir_flags, file_base, dir_offset)
    header += b"\0" * (file_base - len(header))
    directory = struct.pack("<I", len(entries))
    for name, offset, size in entries:
        encoded = f"res://{name}".encode()
        padded = encoded + b"\0" * (-len(encoded) % 4)
        directory += struct.pack("<I", len(padded)) + padded
        directory += struct.pack("<QQ", offset, size) + b"\0" * 16 + struct.pack("<I", file_flags)
    path.write_bytes(header + blobs + directory)
