"""Command line for the extractors: ``uv run python -m bot.extract <command>``.

Sits at the start of the offline data flow (game -> extract -> data/<version>/).

Commands:
    schema              Regenerate the JSON Schema files in ``data/schema/`` from the pydantic
                        models.
    cards-relics        Dump cards and relics from the installed game and write
                        ``data/<version>/cards.json`` and ``relics.json``. ``--check`` writes
                        nothing and exits 1 if the committed files differ from the installed game.
    monsters-encounters The same for ``monsters.json``, ``encounters.json`` and ``acts.json``.
    potions-powers      The same for ``potions.json`` and ``powers.json``.
    enchantments        The same for ``enchantments.json``.
    events              The same for ``events.json`` (events, ancients and each act's event pools).
    diff                Compare two ``data/<version>/`` folders and report what a patch changed:
                        new and removed items, changed numbers, new mechanics.
"""

import argparse
import sys
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

from bot.extract import (
    cards_relics,
    diff,
    enchantments,
    events,
    monsters_encounters,
    potions_powers,
)
from bot.extract.localization import LocalizationError, load_loc_table
from bot.extract.model_dump import (
    DEFAULT_DATA_DIR,
    REPO_ROOT,
    ModelDumpError,
    load_model_dump,
    run_model_dump,
)
from bot.extract.output import to_json_text
from bot.extract.pck import PckError
from bot.extract.schema import write_json_schemas
from bot.game_version import read_game_version

DATA_DIR = REPO_ROOT / "data"

# (raw dump, the game's .pck, installed version, parsed args) -> files written or drifted
Writer = Callable[[dict[str, Any], Path, str, argparse.Namespace], list[Path]]


def _cards_relics(
    raw: dict[str, Any], pck: Path, version: str, args: argparse.Namespace
) -> list[Path]:
    return cards_relics.write_data(
        raw,
        load_loc_table(pck, "cards"),
        load_loc_table(pck, "relics"),
        args.out,
        version,
        check=args.check,
    )


def _monsters_encounters(
    raw: dict[str, Any], pck: Path, version: str, args: argparse.Namespace
) -> list[Path]:
    return monsters_encounters.write_data(
        raw,
        load_loc_table(pck, "monsters"),
        load_loc_table(pck, "encounters"),
        args.out,
        version,
        check=args.check,
    )


def _potions_powers(
    raw: dict[str, Any], pck: Path, version: str, args: argparse.Namespace
) -> list[Path]:
    return potions_powers.write_data(
        raw,
        load_loc_table(pck, "potions"),
        load_loc_table(pck, "powers"),
        args.out,
        version,
        check=args.check,
    )


def _enchantments(
    raw: dict[str, Any], pck: Path, version: str, args: argparse.Namespace
) -> list[Path]:
    return enchantments.write_data(
        raw, load_loc_table(pck, "enchantments"), args.out, version, check=args.check
    )


def _events(raw: dict[str, Any], pck: Path, version: str, args: argparse.Namespace) -> list[Path]:
    return events.write_data(
        raw,
        load_loc_table(pck, "events"),
        load_loc_table(pck, "ancients"),
        args.out,
        version,
        check=args.check,
    )


def _shown(path: Path) -> Path:
    """``path`` relative to the repo when it is inside it (``--out`` can point anywhere)."""
    try:
        return path.relative_to(REPO_ROOT)
    except ValueError:
        return path


def _run(args: argparse.Namespace, write: Writer) -> int:
    """Dump (or load) the raw data, hand it to ``write``, and report like a linter would."""
    game_dir: Path = args.game_dir
    resources = game_dir.parent  # release_info.json and the .pck sit next to the data dir
    try:
        if args.dump:
            raw = load_model_dump(args.dump)
        else:
            with tempfile.TemporaryDirectory() as tmp:
                raw = run_model_dump(game_dir, Path(tmp) / "dump.json")
        written = write(
            raw,
            resources / "Slay the Spire 2.pck",
            read_game_version(resources / "release_info.json"),
            args,
        )
    except (ModelDumpError, PckError, LocalizationError, ValueError, KeyError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    if args.check:
        for path in written:
            print(f"differs or missing: {path}", file=sys.stderr)
        return 1 if written else 0
    for path in written:
        print(f"wrote {_shown(path)}")
    return 0


def _diff(args: argparse.Namespace) -> int:
    """Read two data folders, diff them and print or write the report. Exit 1 on an error."""
    try:
        report = diff.diff_versions(
            diff.load_version(args.data_root, args.old), diff.load_version(args.data_root, args.new)
        )
    except (OSError, ValueError, KeyError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    text = to_json_text(report) if args.format == "json" else diff.render_text(report)
    if args.out is None:
        sys.stdout.write(text)
        return 0
    try:
        args.out.write_text(text, encoding="utf-8")
    except OSError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


def _add_extract_flags(parser: argparse.ArgumentParser) -> None:
    parser.add_argument(
        "--game-dir", type=Path, default=DEFAULT_DATA_DIR, help="game data_* folder"
    )
    parser.add_argument("--dump", type=Path, help="use this raw dump instead of running ModelDump")
    parser.add_argument("--out", type=Path, default=DATA_DIR, help="data root (default: ./data)")
    parser.add_argument("--check", action="store_true", help="write nothing; exit 1 on any drift")


def main(argv: list[str] | None = None) -> int:
    """Run one extractor command and return the process exit code."""
    parser = argparse.ArgumentParser(prog="python -m bot.extract", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("schema", help="regenerate data/schema/*.schema.json")
    _add_extract_flags(commands.add_parser("cards-relics", help="extract cards and relics"))
    _add_extract_flags(
        commands.add_parser("monsters-encounters", help="extract monsters, encounters and acts")
    )
    _add_extract_flags(commands.add_parser("potions-powers", help="extract potions and powers"))
    _add_extract_flags(commands.add_parser("enchantments", help="extract enchantments"))
    _add_extract_flags(commands.add_parser("events", help="extract events, ancients, event pools"))
    patch = commands.add_parser("diff", help="report what a patch changed between two versions")
    patch.add_argument("old", help="the older version folder under the data root, e.g. v0.107.1")
    patch.add_argument("new", help="the newer version folder, e.g. v0.111.1")
    patch.add_argument(
        "--data-root", type=Path, default=DATA_DIR, help="data root (default: ./data)"
    )
    patch.add_argument("--format", choices=("text", "json"), default="text")
    patch.add_argument("--out", type=Path, help="write the report here instead of printing it")
    args = parser.parse_args(argv)

    if args.command == "diff":
        return _diff(args)
    if args.command == "schema":
        for path in write_json_schemas(DATA_DIR / "schema"):
            print(f"wrote {_shown(path)}")
        return 0
    writers: dict[str, Writer] = {
        "cards-relics": _cards_relics,
        "monsters-encounters": _monsters_encounters,
        "potions-powers": _potions_powers,
        "enchantments": _enchantments,
        "events": _events,
    }
    return _run(args, writers[args.command])


if __name__ == "__main__":
    sys.exit(main())
