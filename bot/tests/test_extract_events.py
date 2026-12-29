"""Tests for the events transform, on a small excerpt of the real dump.

``model_dump_events_sample.json`` is cut from a real ``ModelDump`` run on v0.111.1: AromaOfChaos
(two plain handlers), DenseVegetation (a later page, a fight and ``IsAllowed``), SelfHelpBook
(locked options), Amalgamator (an ``IsAllowed`` that reads the deck), Neow (an ancient that offers
relics), TheArchitect (in no pool, uses the ``ancients`` table), the Fake Merchant, and the two
deprecated classes.
The expectations were written first, from the decompiled source.
"""

import copy
import json
from pathlib import Path

import jsonschema
import pytest

from bot.extract.events import build_events, write_data
from bot.extract.output import to_json_text
from bot.tools.record_fixture import FIXTURES_ROOT

SAMPLE = FIXTURES_ROOT / "v0.111.1" / "extract" / "model_dump_events_sample.json"
SCHEMA_DIR = Path(__file__).resolve().parents[2] / "data" / "schema"


@pytest.fixture
def raw() -> dict:
    return json.loads(SAMPLE.read_text())


def _tables(raw: dict) -> tuple[dict[str, str], dict[str, str]]:
    """Rules text for the sample: every dumped option key has a title, plus two extra pages."""
    events = {"events": {}, "ancients": {}}
    for event in raw["events"]:
        table = events[event["loc_table"]]
        if not event["id"].startswith("DEPRECATED"):
            table[f"{event['id']}.title"] = event["id"].title()
        for key in event["option_handlers"]:
            page_prefix = key.rsplit(".options.", 1)[0]
            table[f"{page_prefix}.description"] = f"page text of {page_prefix}"
            table[f"{key}.title"] = f"title of {key}"
            table[f"{key}.description"] = f"description of {key}"
    events["events"]["AROMA_OF_CHAOS.pages.LET_GO.description"] = "You let go."
    events["events"]["AROMA_OF_CHAOS.pages.MAINTAIN_CONTROL.description"] = "You hold on."
    events["ancients"]["NEOW.epithet"] = "Ancient"
    return events["events"], events["ancients"]


@pytest.fixture
def loc(raw):
    return _tables(raw)


@pytest.fixture
def events(raw, loc):
    return {e.id: e for e in build_events(raw, *loc).events}


def test_a_plain_event_has_its_pages_in_order_and_options_wired_to_handlers(events):
    aroma = events["AROMA_OF_CHAOS"]
    assert [p.id for p in aroma.pages] == ["INITIAL", "LET_GO", "MAINTAIN_CONTROL"]
    initial = aroma.pages[0]
    assert {o.id: o.handler for o in initial.options} == {
        "LET_GO": "LetGo",
        "MAINTAIN_CONTROL": "MaintainControl",
    }
    assert aroma.pages[1].description == "You let go." and aroma.pages[1].options == []


def test_handlers_list_the_commands_they_call(events):
    handlers = {h.name: h for h in events["AROMA_OF_CHAOS"].handlers}
    assert "CardCmd.Upgrade" in handlers["MaintainControl"].commands
    assert "CardSelectCmd.FromDeckForTransformation" in handlers["LetGo"].commands


def test_a_later_page_option_is_found_and_a_fight_handler_names_its_encounter(events):
    dense = events["DENSE_VEGETATION"]
    pages = {p.id: p for p in dense.pages}
    assert [o.id for o in pages["REST"].options] == ["FIGHT"]
    assert pages["REST"].options[0].handler == "Fight"
    fight = {h.name: h for h in dense.handlers}["Fight"]
    assert fight.references.encounters == ["DENSE_VEGETATION_EVENT_ENCOUNTER"]
    assert {v.name: v.base for v in dense.vars}["HpLoss"] == 8


def test_an_event_that_starts_a_fight_outside_any_option_still_names_its_encounter(events):
    """FakeMerchant's fight starts from a method no option is wired to, so it has no handlers."""
    merchant = events["FAKE_MERCHANT"]
    assert merchant.handlers == []
    assert merchant.references.encounters == ["FAKE_MERCHANT_EVENT_ENCOUNTER"]


def test_event_wide_references_include_every_handlers_and_an_ancients_offers(events):
    dense = events["DENSE_VEGETATION"]
    assert "DENSE_VEGETATION_EVENT_ENCOUNTER" in dense.references.encounters
    assert "PlayerCmd.GainGold" in dense.commands
    neow = events["NEOW"]
    assert set(neow.offers) <= set(neow.references.relics)


def test_is_allowed_is_a_hint_of_what_it_reads(events):
    hint = events["AMALGAMATOR"].is_allowed
    assert hint is not None and hint.method == "IsAllowed"
    assert "Player.get_Deck" in hint.reads and 2 in hint.literals
    assert events["AROMA_OF_CHAOS"].is_allowed is None


def test_locked_options_are_flagged_and_have_no_handler(events):
    options = {o.id: o for o in events["SELF_HELP_BOOK"].pages[0].options}
    assert (
        options["READ_THE_BACK_LOCKED"].locked and options["READ_THE_BACK_LOCKED"].handler is None
    )
    assert not options["READ_THE_BACK"].locked and options["READ_THE_BACK"].handler == "ReadTheBack"


def test_an_ancient_offers_its_relics_and_uses_the_ancients_table(events):
    neow = events["NEOW"]
    assert (neow.kind, neow.loc_table, neow.layout_type) == ("ancient", "ancients", "Ancient")
    assert len(neow.offers) == 30 and neow.offers == sorted(neow.offers)
    assert neow.text.epithet == "Ancient"


def test_an_event_in_no_pool_is_flagged_and_keeps_its_encounter(events):
    architect = events["THE_ARCHITECT"]
    assert architect.in_pool is False and architect.loc_table == "ancients"
    assert architect.canonical_encounter == "THE_ARCHITECT_EVENT_ENCOUNTER"


def test_deprecated_classes_are_flagged_and_may_lack_a_title(events):
    for event_id in ("DEPRECATED_EVENT", "DEPRECATED_ANCIENT_EVENT"):
        assert events[event_id].deprecated and events[event_id].text.title is None
    assert not events["NEOW"].deprecated


def test_pools_say_which_act_rolls_what(raw, loc):
    pools = build_events(raw, *loc).pools
    acts = {a.act: a for a in pools.acts}
    assert acts["OVERGROWTH"].events == ["AROMA_OF_CHAOS", "DENSE_VEGETATION"]
    assert acts["OVERGROWTH"].ancients == ["NEOW"]
    assert acts["HIVE"].events == ["AMALGAMATOR"]
    assert pools.shared_events == ["FAKE_MERCHANT", "SELF_HELP_BOOK"]
    assert pools.shared_ancients == []


def test_a_pool_that_names_a_missing_event_raises(raw, loc):
    raw["event_pools"]["acts"][0]["events"].append("NO_SUCH_EVENT")
    with pytest.raises(ValueError, match="NO_SUCH_EVENT"):
        build_events(raw, *loc)


def test_in_pool_must_agree_with_the_pools(raw, loc):
    raw["events"][0]["in_pool"] = False  # AROMA_OF_CHAOS is in Overgrowth's list
    with pytest.raises(ValueError, match="AROMA_OF_CHAOS"):
        build_events(raw, *loc)


def test_an_event_without_a_title_raises_and_names_the_key(raw, loc):
    events_loc, ancients_loc = loc
    del events_loc["AROMA_OF_CHAOS.title"]
    with pytest.raises(KeyError, match="AROMA_OF_CHAOS.title"):
        build_events(raw, events_loc, ancients_loc)


def test_duplicate_ids_raise(raw, loc):
    raw["events"].append(copy.deepcopy(raw["events"][0]))
    with pytest.raises(ValueError, match="duplicate event ids"):
        build_events(raw, *loc)


def test_an_enum_value_from_a_future_patch_fails_validation(raw, loc):
    raw["events"][0]["layout_type"] = "Cinematic"
    with pytest.raises(ValueError, match="layout_type"):
        build_events(raw, *loc)


def test_output_is_deterministic_and_matches_the_json_schema(raw, loc):
    built = build_events(raw, *loc)
    text = to_json_text(built)
    assert text == to_json_text(built)
    schema = json.loads((SCHEMA_DIR / "events.schema.json").read_text())
    jsonschema.validate(json.loads(text), schema)


def test_write_data_refuses_a_dump_from_another_game_version(raw, loc, tmp_path):
    with pytest.raises(ValueError, match="re-dump"):
        write_data(raw, *loc, tmp_path, "v0.999.0")
    assert list(tmp_path.iterdir()) == []


def test_check_mode_reports_drift_without_writing(raw, loc, tmp_path):
    version = raw["header"]["game_version"]
    assert [p.name for p in write_data(raw, *loc, tmp_path, version, check=True)] == ["events.json"]
    assert list(tmp_path.iterdir()) == []
    assert len(write_data(raw, *loc, tmp_path, version)) == 1
    assert write_data(raw, *loc, tmp_path, version, check=True) == []
    (tmp_path / version / "events.json").write_text("{}")
    assert len(write_data(raw, *loc, tmp_path, version, check=True)) == 1
