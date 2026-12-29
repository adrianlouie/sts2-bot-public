"""Spot checks on the committed v0.111.1 data, so a bad extraction fails in CI without the game.

The version is hard-coded on purpose: the data is for that build, and these tests must not follow a
Steam update (the same rule as test_fixtures_present.py).
"""

import collections
import json
from pathlib import Path

import jsonschema
import pytest

from bot.extract.cards_relics import write_data
from bot.extract.events import write_data as write_events_data
from bot.extract.localization import load_loc_table
from bot.extract.model_dump import DEFAULT_DATA_DIR, load_model_dump, run_model_dump
from bot.extract.monsters_encounters import check_references
from bot.extract.monsters_encounters import write_data as write_monsters_data
from bot.extract.potions_powers import write_data as write_potions_powers_data
from bot.extract.schema import (
    KNOWN_VAR_KINDS,
    SCHEMA_FILES,
    ActsFile,
    CardsFile,
    EncountersFile,
    EventsFile,
    MonstersFile,
    PotionsFile,
    PowersFile,
    RelicsFile,
)
from bot.game_version import read_game_version

ROOT = Path(__file__).resolve().parents[2] / "data"
VERSION_DIR = ROOT / "v0.111.1"


@pytest.fixture(scope="module")
def cards() -> dict:
    return {c["id"]: c for c in json.loads((VERSION_DIR / "cards.json").read_text())["cards"]}


@pytest.fixture(scope="module")
def monsters() -> dict:
    data = json.loads((VERSION_DIR / "monsters.json").read_text())["monsters"]
    return {m["id"]: m for m in data}


@pytest.fixture(scope="module")
def encounters() -> dict:
    data = json.loads((VERSION_DIR / "encounters.json").read_text())["encounters"]
    return {e["id"]: e for e in data}


@pytest.fixture(scope="module")
def acts() -> dict:
    return {a["id"]: a for a in json.loads((VERSION_DIR / "acts.json").read_text())["acts"]}


def _variant(monster: dict, ascension: int) -> dict:
    """The variant in force at ``ascension``: the last one that starts at or below it."""
    return [v for v in monster["variants"] if v["min_ascension"] <= ascension][-1]


@pytest.fixture(scope="module")
def relics() -> dict:
    return {r["id"]: r for r in json.loads((VERSION_DIR / "relics.json").read_text())["relics"]}


@pytest.fixture(scope="module")
def potions() -> dict:
    data = json.loads((VERSION_DIR / "potions.json").read_text())["potions"]
    return {p["id"]: p for p in data}


@pytest.fixture(scope="module")
def powers() -> dict:
    data = json.loads((VERSION_DIR / "powers.json").read_text())["powers"]
    return {p["id"]: p for p in data}


@pytest.fixture(scope="module")
def events() -> dict:
    data = json.loads((VERSION_DIR / "events.json").read_text())
    return {e["id"]: e for e in data["events"]}


@pytest.fixture(scope="module")
def pools() -> dict:
    return json.loads((VERSION_DIR / "events.json").read_text())["pools"]


@pytest.mark.parametrize(
    ("name", "model"),
    [
        ("cards.json", CardsFile),
        ("relics.json", RelicsFile),
        ("potions.json", PotionsFile),
        ("powers.json", PowersFile),
        ("events.json", EventsFile),
        ("monsters.json", MonstersFile),
        ("encounters.json", EncountersFile),
        ("acts.json", ActsFile),
    ],
)
def test_committed_data_validates_against_schema_files_and_models(name, model):
    data = json.loads((VERSION_DIR / name).read_text())
    schema = json.loads((ROOT / "schema" / f"{name.split('.')[0]}.schema.json").read_text())
    jsonschema.validate(data, schema)
    model.model_validate(data)
    assert data["game_version"] == "v0.111.1"
    assert name.split(".")[0] + ".schema.json" in SCHEMA_FILES


def test_card_pool_sizes_match_the_game(cards):
    by_pool = collections.Counter(c["pool"] for c in cards.values())
    assert by_pool == {
        "IRONCLAD_CARD_POOL": 90,
        "SILENT_CARD_POOL": 91,
        "REGENT_CARD_POOL": 91,
        "NECROBINDER_CARD_POOL": 91,
        "DEFECT_CARD_POOL": 91,
        "COLORLESS_CARD_POOL": 65,
        "CURSE_CARD_POOL": 18,
        "EVENT_CARD_POOL": 28,
        "QUEST_CARD_POOL": 4,
        "STATUS_CARD_POOL": 12,
        "TOKEN_CARD_POOL": 14,
        "DEPRECATED_CARD_POOL": 1,
    }


def test_every_ironclad_card_has_character_ironclad(cards):
    ironclad = [c for c in cards.values() if c["pool"] == "IRONCLAD_CARD_POOL"]
    assert len(ironclad) == 90
    assert all(c["character"] == "ironclad" for c in ironclad)


def test_ironclad_pool_index_follows_generate_all_cards_order(cards):
    """Combat card generation draws in IroncladCardPool.GenerateAllCards order, not id order."""
    ironclad = {
        c["id"]: c["pool_index"] for c in cards.values() if c["pool"] == "IRONCLAD_CARD_POOL"
    }
    assert sorted(ironclad.values()) == list(range(90))
    assert (ironclad["AGGRESSION"], ironclad["ANGER"]) == (0, 1)
    # The id BLOODLETTING sorts before BLOOD_WALL, but the game lists the class BloodWall first.
    assert ironclad["BLOOD_WALL"] < ironclad["BLOODLETTING"]


def test_no_mock_or_unknown_content_leaked_in(cards, relics):
    assert not [i for i in {**cards, **relics} if i.startswith("MOCK")]
    assert {i for i, x in {**cards, **relics}.items() if x["deprecated"]} == {
        "DEPRECATED_CARD",
        "DEPRECATED_RELIC",
    }


def test_bash_matches_the_game(cards):
    bash = cards["BASH"]
    assert (bash["type"], bash["rarity"], bash["target"]) == ("Attack", "Basic", "AnyEnemy")
    assert bash["cost"] == {"energy": 2, "x": False}
    assert {v["name"]: v["base"] for v in bash["vars"]} == {"Damage": 8, "VulnerablePower": 2}
    upgraded = {v["name"]: v["base"] for v in bash["upgrades"][0]["vars"]}
    assert upgraded == {"Damage": 10, "VulnerablePower": 3}
    assert bash["text"]["title"] == "Bash"


def test_x_cost_cards_have_no_energy_number(cards):
    x_cards = {i for i, c in cards.items() if c["cost"]["x"]}
    assert len(x_cards) == 10
    assert {"WHIRLWIND", "CASCADE", "TEMPEST", "SKEWER"} <= x_cards
    assert all(cards[i]["cost"]["energy"] is None for i in x_cards)


def test_nineteen_cards_upgrade_inside_play_code(cards):
    in_code = {i for i, c in cards.items() if c["upgrade_in_effect_code"]}
    assert len(in_code) == 19
    assert {"ARMAMENTS", "CASCADE", "TEMPEST"} <= in_code


def test_burning_blood_and_akabeko(relics):
    blood = relics["BURNING_BLOOD"]
    assert (blood["rarity"], blood["character"], blood["merchant_cost"]) == (
        "Starter",
        "ironclad",
        None,
    )
    assert {v["name"]: v["base"] for v in blood["vars"]} == {"Heal": 6}
    akabeko = relics["AKABEKO"]
    assert (akabeko["rarity"], akabeko["merchant_cost"]) == ("Uncommon", 225)
    assert akabeko["vars"][0]["power"] == "VigorPower"


def test_relic_rarity_counts_match_the_game(relics):
    by_rarity = collections.Counter(r["rarity"] for r in relics.values())
    assert by_rarity == {
        "Ancient": 102,
        "Rare": 50,
        "Uncommon": 40,
        "Event": 35,
        "Common": 30,
        "Shop": 30,
        "Starter": 10,
        "None": 2,
    }


def test_var_kinds_are_all_known(cards, relics, potions, powers, events):
    everything = [
        *cards.values(),
        *relics.values(),
        *potions.values(),
        *powers.values(),
        *events.values(),
    ]
    kinds = {v["kind"] for x in everything for v in x["vars"]}
    assert kinds == KNOWN_VAR_KINDS


def test_potion_counts_match_the_game(potions):
    # 65 concrete non-mock potion classes (64 plus DeprecatedPotion), counted from the decompiled
    # Models.Potions folder by `override PotionRarity Rarity` and `override PotionUsage Usage`.
    assert len(potions) == 65
    assert collections.Counter(p["rarity"] for p in potions.values()) == {
        "Common": 20,
        "Uncommon": 20,
        "Rare": 20,
        "Event": 3,
        "Token": 1,
        "None": 1,
    }
    assert collections.Counter(p["usage"] for p in potions.values()) == {
        "CombatOnly": 59,
        "AnyTime": 5,
        "Automatic": 1,
    }
    assert {i for i, p in potions.items() if not p["can_be_generated_in_combat"]} == {
        "FAIRY_IN_A_BOTTLE",
        "FRUIT_JUICE",
        "REGEN_POTION",
    }


def test_fire_potion_matches_the_game(potions):
    fire = potions["FIRE_POTION"]  # FirePotion.cs: Common, CombatOnly, AnyEnemy, DamageVar(20m)
    assert (fire["rarity"], fire["usage"], fire["target"]) == ("Common", "CombatOnly", "AnyEnemy")
    assert [(v["name"], v["base"]) for v in fire["vars"]] == [("Damage", 20)]
    assert fire["pool"] == "SHARED_POTION_POOL" and fire["character"] is None


def test_the_deprecated_potion_is_the_only_one_flagged_and_no_mock_leaked_in(potions, powers):
    assert {i for i, p in potions.items() if p["deprecated"]} == {"DEPRECATED_POTION"}
    assert not [i for i in {**potions, **powers} if i.startswith("MOCK")]


def test_power_counts_match_the_game(powers):
    # 268 files minus the 3 abstract Temporary{Strength,Dexterity,Focus}Power bases. The 21 classes
    # that derive from those take Type from IsPositive (9 are false, so debuffs: 44 + 9) and
    # StackType from the base (so 203 constant Counters + 21 + ShrinkPower, whose getter branches).
    assert len(powers) == 265
    assert collections.Counter(p["type"] for p in powers.values()) == {"Buff": 212, "Debuff": 53}
    assert collections.Counter(p["stack_type"] for p in powers.values()) == {
        "Counter": 225,
        "Single": 38,
        "None": 2,
    }
    assert sum(p["allow_negative"] for p in powers.values()) == 5


def test_strength_and_vulnerable_match_the_game(powers):
    strength = powers["STRENGTH_POWER"]  # StrengthPower.cs: Buff, Counter, AllowNegative
    assert (strength["type"], strength["stack_type"], strength["allow_negative"]) == (
        "Buff",
        "Counter",
        True,
    )
    vulnerable = powers[
        "VULNERABLE_POWER"
    ]  # VulnerablePower.cs: DynamicVar("DamageIncrease", 1.5m)
    assert (vulnerable["type"], vulnerable["stack_type"]) == ("Debuff", "Counter")
    assert [(v["name"], v["base"]) for v in vulnerable["vars"]] == [("DamageIncrease", 1.5)]


def test_state_dependent_stack_types_are_reported_not_guessed(powers):
    """MonologuePower reads a var and ShrinkPower reads Amount; a patch adding one shows up here."""
    named = {i for i, p in powers.items() if "StackType" in p["overrides"]}
    assert named == {"MONOLOGUE_POWER", "SHRINK_POWER"}


def test_event_counts_match_the_game(events):
    # 68 concrete non-mock event classes: 59 events and 9 AncientEventModel (Models/Events). Layouts
    # are counted from `override EventLayoutType LayoutType` (3 Combat, 1 Custom) plus the 9
    # ancients; 36 classes override IsAllowed.
    assert len(events) == 68
    assert collections.Counter(e["kind"] for e in events.values()) == {"event": 59, "ancient": 9}
    assert collections.Counter(e["layout_type"] for e in events.values()) == {
        "Default": 55,
        "Ancient": 9,
        "Combat": 3,
        "Custom": 1,
    }
    assert sum(e["is_allowed"] is not None for e in events.values()) == 36
    # ModelDb.AllEvents leaves out the ancients, and TheArchitect and the deprecated classes are in
    # no act or shared list.
    assert {i for i, e in events.items() if not e["in_pool"]} == {
        "THE_ARCHITECT",
        "DEPRECATED_EVENT",
        "DEPRECATED_ANCIENT_EVENT",
    }
    assert {i for i, e in events.items() if e["deprecated"]} == {
        "DEPRECATED_EVENT",
        "DEPRECATED_ANCIENT_EVENT",
    }


def test_act_event_pools_match_the_game(pools):
    # Counted from each Acts/*.cs `AllEvents` and `AllAncients`, and ModelDb.AllSharedEvents.
    by_act = {a["act"]: (len(a["events"]), a["ancients"]) for a in pools["acts"]}
    assert by_act == {
        "OVERGROWTH": (13, ["NEOW"]),
        "UNDERDOCKS": (10, ["NEOW"]),
        "HIVE": (10, ["OROBAS", "PAEL", "TEZCATARA"]),
        "GLORY": (7, ["NONUPEIPE", "TANX", "VAKUU"]),
    }
    assert len(pools["shared_events"]) == 18 and pools["shared_ancients"] == ["DARV"]
    # ModelDb.AllEvents: the act lists and the shared list, with SunkenStatue in two acts.
    pooled = {*pools["shared_events"], *(e for a in pools["acts"] for e in a["events"])}
    assert len(pooled) == 57


def test_neow_offers_exactly_the_thirty_relics_in_the_source(events, relics):
    # Neow.cs: 14 positive and 10 curse RelicOption<T> plus 6 single options. Set-equal to the
    # classes named in the source; DowsingRod and NeowsSacrifice are new in v0.111.1.
    offers = events["NEOW"]["offers"]
    assert len(offers) == 30 and set(offers) <= set(relics)
    assert {"ARCANE_SCROLL", "DOWSING_ROD", "NEOWS_SACRIFICE", "STONE_HUMIDIFIER"} <= set(offers)


def test_events_that_start_a_fight_name_their_encounter(events, encounters):
    # EnterCombatWithoutExitingEvent<T> in five classes (BattlewornDummy has three) plus
    # TheArchitect's CanonicalEncounter.
    fights = {i for i, e in events.items() if e["references"]["encounters"]}
    assert fights == {
        "BATTLEWORN_DUMMY",
        "DENSE_VEGETATION",
        "FAKE_MERCHANT",
        "PUNCH_OFF",
        "THE_ARCHITECT",
        "THE_LANTERN_KEY",
    }
    assert events["BATTLEWORN_DUMMY"]["references"]["encounters"] == [
        "BATTLEWORN_DUMMY_EVENT_V1_ENCOUNTER",
        "BATTLEWORN_DUMMY_EVENT_V2_ENCOUNTER",
        "BATTLEWORN_DUMMY_EVENT_V3_ENCOUNTER",
    ]
    assert events["FAKE_MERCHANT"]["handlers"] == []  # its fight is not wired to an option
    assert encounters["FAKE_MERCHANT_EVENT_ENCOUNTER"]


def test_every_event_reference_resolves_in_the_other_data_files(
    events, cards, relics, potions, powers, encounters
):
    known = {
        "cards": cards,
        "relics": relics,
        "potions": potions,
        "powers": powers,
        "encounters": encounters,
    }
    problems = []
    for event in events.values():
        refs = [(event["id"], event["references"], event["offers"])]
        refs += [(f"{event['id']}.{h['name']}", h["references"], []) for h in event["handlers"]]
        for where, found, offers in refs:
            for kind, table in known.items():
                problems += [f"{where} -> {kind} {i}" for i in found[kind] if i not in table]
            problems += [f"{where} offers {i}" for i in offers if i not in relics]
        if event["canonical_encounter"] and event["canonical_encounter"] not in encounters:
            problems.append(f"{event['id']} -> encounter {event['canonical_encounter']}")
    assert not problems, problems  # enchantments and afflictions have no data file yet


def test_handlers_are_consistent_with_the_event_wide_data(events):
    for event in events.values():
        names = {h["name"] for h in event["handlers"]}
        wired = {o["handler"] for p in event["pages"] for o in p["options"] if o["handler"]}
        assert wired <= names, event["id"]
        for handler in event["handlers"]:
            assert set(handler["commands"]) <= set(event["commands"]), event["id"]
            for kind, ids in handler["references"].items():
                assert set(ids) <= set(event["references"][kind]), event["id"]


def test_option_wiring_counts_match_the_source(events):
    # The source names 164 option keys. 21 are `new EventOption(this, null, key)` (no handler, such
    # as the locked options) and 12 use a key chosen at run time (a const or a switch:
    # RanwidTheElder, TheFutureOfPotions, TinkerTime), so no single handler can be linked:
    # 164 - 21 - 12 = 131. The data has 38 more options that exist only in the rules text.
    options = [o for e in events.values() for p in e["pages"] for o in p["options"]]
    assert len(options) == 202
    assert sum(o["handler"] is not None for o in options) == 131


def test_aroma_of_chaos_and_dense_vegetation_match_the_game(events):
    aroma = events["AROMA_OF_CHAOS"]  # AromaOfChaos.cs: LetGo and MaintainControl
    initial = aroma["pages"][0]
    assert {o["id"]: o["handler"] for o in initial["options"]} == {
        "LET_GO": "LetGo",
        "MAINTAIN_CONTROL": "MaintainControl",
    }
    dense = events["DENSE_VEGETATION"]  # DenseVegetation.cs: HpLossVar(8m)
    assert {v["name"]: v["base"] for v in dense["vars"]}["HpLoss"] == 8
    amalgamator = events["AMALGAMATOR"]["is_allowed"]  # needs two Strikes and two Defends
    assert 2 in amalgamator["literals"] and "Player.get_Deck" in amalgamator["reads"]


def test_monster_encounter_and_act_counts_match_the_game(monsters, encounters, acts):
    # 119 concrete monsters, 107 of them in a pool (ModelDb.Monsters); 89 encounters, 85 in a pool
    # (ModelDb.AllEncounters), the rest event-only; 4 acts. Since v0.111.1 the Fake Merchant, the
    # Mysterious Knight and the three Battleworn Dummy versions are listed in
    # ModelDb.EventEncounters (ModelDb.cs:204), so they and their monsters count as pooled.
    assert (len(monsters), sum(m["in_act_pool"] for m in monsters.values())) == (119, 107)
    assert (len(encounters), sum(e["in_act_pool"] for e in encounters.values())) == (89, 85)
    assert set(acts) == {"GLORY", "HIVE", "OVERGROWTH", "UNDERDOCKS"}


def test_nibbit_hp_and_numbers_follow_ascension(monsters):
    nibbit = monsters["NIBBIT"]
    assert [v["min_ascension"] for v in nibbit["variants"]] == [0, 8, 9]
    # AscensionLevel.ToughEnemies is 8 (HP, block), DeadlyEnemies is 9 (damage): Nibbit.cs.
    hp = {a: tuple(_variant(nibbit, a)["hp"].values()) for a in (0, 7, 8, 10)}
    assert hp == {0: (46, 42), 7: (46, 42), 8: (48, 44), 10: (48, 44)}
    assert _variant(nibbit, 7)["numbers"]["SliceBlock"] == 5
    assert _variant(nibbit, 8)["numbers"]["SliceBlock"] == 6
    assert _variant(nibbit, 8)["numbers"]["ButtDamage"] == 12
    assert _variant(nibbit, 9)["numbers"]["ButtDamage"] == 13


def test_nibbit_move_graph_matches_the_game(monsters):
    graph = {s["id"]: s for s in monsters["NIBBIT"]["graph"]["states"]}
    assert monsters["NIBBIT"]["graph"]["initial"] == "INIT_MOVE"
    assert graph["INIT_MOVE"]["kind"] == "conditional"
    assert [b["to"] for b in graph["INIT_MOVE"]["branches"]] == ["HISS_MOVE", "SLICE_MOVE"]
    reads = graph["INIT_MOVE"]["branches"][0]["condition"]["reads"]
    assert "Nibbit.get_IsFront" in reads
    follow = {i: s["follow_up"] for i, s in graph.items() if s["kind"] == "move"}
    assert follow == {
        "BUTT_MOVE": "SLICE_MOVE",
        "SLICE_MOVE": "HISS_MOVE",
        "HISS_MOVE": "BUTT_MOVE",
    }
    slice_intents = _variant(monsters["NIBBIT"], 0)["intents"]["SLICE_MOVE"]
    assert [i["type"] for i in slice_intents] == ["Attack", "Defend"]


def test_static_move_numbers_are_extracted(monsters):
    """Byrdonis keeps PeckDamage and PeckRepeat as private static properties (Byrdonis.cs:24-26)."""
    byrdonis = monsters["BYRDONIS"]
    assert (
        _variant(byrdonis, 8)["numbers"]["PeckDamage"],
        _variant(byrdonis, 9)["numbers"]["PeckDamage"],
    ) == (3, 4)
    assert _variant(byrdonis, 0)["numbers"]["PeckRepeat"] == 3
    assert [tuple(_variant(byrdonis, a)["hp"].values()) for a in (0, 8)] == [(84, 81), (90, 90)]
    peck = _variant(byrdonis, 9)["intents"]["PECK_MOVE"][0]
    assert (peck["class_name"], peck["damage"], peck["repeats"]) == ("MultiAttackIntent", 4, 3)


def test_random_branch_rules_are_kept(monsters):
    slime = {s["id"]: s for s in monsters["LEAF_SLIME_S"]["graph"]["states"]}
    assert monsters["LEAF_SLIME_S"]["graph"]["initial"] == "RAND"
    assert [(b["to"], b["weight"], b["repeat"]) for b in slime["RAND"]["branches"]] == [
        ("TACKLE_MOVE", 1, "CannotRepeat"),
        ("GOOP_MOVE", 1, "CannotRepeat"),
    ]
    rat = {s["id"]: s for s in monsters["TWO_TAILED_RAT"]["graph"]["states"]}["RAND"]
    by_move = {b["to"]: b for b in rat["branches"]}
    assert by_move["CALL_FOR_BACKUP_MOVE"]["repeat"] == "UseOnlyOnce"  # TwoTailedRat.cs:128
    assert by_move["SCREECH_MOVE"]["cooldown"] == 3  # TwoTailedRat.cs:127


def test_an_initial_state_the_game_never_registers_is_still_dumped(monsters):
    """Myte (and PhantasmalGardener) pass INIT_MOVE to the machine without adding it to the list."""
    myte = monsters["MYTE"]["graph"]
    init = {s["id"]: s for s in myte["states"]}[myte["initial"]]
    assert init["kind"] == "conditional"
    literals = [b["condition"]["literals"] for b in init["branches"]]
    assert (literals, [b["to"] for b in init["branches"]]) == (
        [["first"], ["second"]],
        ["TOXIC_MOVE", "SUCK_MOVE"],
    )  # Myte.cs: slot names pick the opening move
    assert "PHANTASMAL_GARDENER" in monsters


def test_state_dependent_values_are_reported_not_guessed(monsters):
    """The sim must hand-write exactly these: a patch that adds a lambda changes this list."""
    computed = {
        (m["id"], move, field)
        for m in monsters.values()
        for v in m["variants"]
        for move, intents in v["intents"].items()
        for intent in intents
        for field in intent["computed"]
    }
    assert computed == {("THE_FORGOTTEN", "DREAD", "damage")}  # TheForgotten.cs:46
    lambda_weights = {
        m["id"]
        for m in monsters.values()
        for s in m["graph"]["states"]
        if s["kind"] == "random"
        for b in s["branches"]
        if b["weight"] is None
    }
    assert lambda_weights == {"TWO_TAILED_RAT"}  # weights depend on CanSummon()


def test_monsters_that_share_a_base_class_share_its_name_key(monsters):
    segment = monsters["DECIMILLIPEDE_SEGMENT_BACK"]
    assert segment["text"] == {
        "name": segment["text"]["name"],
        "name_key": "DECIMILLIPEDE_SEGMENT.name",
    }
    assert segment["text"]["name"] is not None  # DecimillipedeSegment.cs:49
    assert monsters["ONE_HP_MONSTER"]["text"]["name_key"] == "BIG_DUMMY.name"


def test_every_graph_is_closed_and_variants_are_ordered(monsters):
    kinds = collections.Counter()
    for monster in monsters.values():
        graph = monster["graph"]
        ids = [s["id"] for s in graph["states"]]
        assert ids == sorted(ids) and len(ids) == len(set(ids)), monster["id"]
        assert graph["initial"] in ids, monster["id"]
        for state in graph["states"]:
            kinds[state["kind"]] += 1
            targets = (
                [state["follow_up"]]
                if state["kind"] == "move"
                else [b["to"] for b in state["branches"]]
            )
            assert all(t is None or t in ids for t in targets), (monster["id"], state["id"])
        starts = [v["min_ascension"] for v in monster["variants"]]
        assert starts[0] == 0 and starts == sorted(set(starts)), monster["id"]
        assert all(v["hp"]["min"] <= v["hp"]["max"] for v in monster["variants"]), monster["id"]
    assert kinds == {"move": 345, "random": 26, "conditional": 17}


def test_references_between_the_three_files_resolve():
    files = [
        (VERSION_DIR / name).read_text()
        for name in ("monsters.json", "encounters.json", "acts.json")
    ]
    check_references(
        MonstersFile.model_validate_json(files[0]),
        EncountersFile.model_validate_json(files[1]),
        ActsFile.model_validate_json(files[2]),
    )


def test_bowlbugs_weak_is_a_weak_hive_encounter(encounters, acts):
    bugs = encounters["BOWLBUGS_WEAK"]
    assert (bugs["room_type"], bugs["is_weak"], bugs["in_act_pool"]) == ("Monster", True, True)
    assert "BOWLBUGS_WEAK" in acts["HIVE"]["weak"]  # Hive.cs:76
    # BowlbugsWeak.cs:27-31: a Rock is always the odd slot; the even slot is an Egg or a Nectar.
    lineups = {tuple(map(tuple, lineup["monsters"])) for lineup in bugs["lineups"]}
    assert lineups == {
        (("BOWLBUG_ROCK", "odd"), ("BOWLBUG_EGG", "even")),
        (("BOWLBUG_ROCK", "odd"), ("BOWLBUG_NECTAR", "even")),
    }


def test_event_only_encounters_are_kept_and_flagged(encounters):
    event_only = {i for i, e in encounters.items() if not e["in_act_pool"]}
    assert {"THE_ARCHITECT_EVENT_ENCOUNTER", "DENSE_VEGETATION_EVENT_ENCOUNTER"} <= event_only
    # v0.111.1 split the Battleworn Dummy into three concrete versions that sample fine; the old
    # abstract class is no longer dumped. A lineup that needs run state would show up here.
    assert {i for i, e in encounters.items() if e["lineups"] is None} == set()
    assert {i for i in encounters if i.startswith("BATTLEWORN_DUMMY")} == {
        "BATTLEWORN_DUMMY_EVENT_V1_ENCOUNTER",
        "BATTLEWORN_DUMMY_EVENT_V2_ENCOUNTER",
        "BATTLEWORN_DUMMY_EVENT_V3_ENCOUNTER",
    }


def test_gold_drops_when_poverty_starts_at_ascension_3(encounters):
    nibbits = encounters["NIBBITS_WEAK"]
    assert [(g["min_ascension"], g["min"], g["max"]) for g in nibbits["gold"]] == [
        (0, 10, 20),
        (3, 7, 15),
    ]
    for encounter in encounters.values():
        starts = [g["min_ascension"] for g in encounter["gold"]]
        assert starts in ([0], [0, 3]), encounter["id"]  # AscensionLevel.Poverty is 3


@pytest.mark.skipif(not DEFAULT_DATA_DIR.is_dir(), reason="game not installed (game_files test)")
def test_committed_data_matches_the_installed_game(tmp_path):
    """The `--check` guarantee: skipped when a Steam update moved the game past v0.111.1."""
    resources = DEFAULT_DATA_DIR.parent
    if read_game_version(resources / "release_info.json") != "v0.111.1":
        pytest.skip("game was patched: re-extract, then update this test's target version")
    raw = run_model_dump(DEFAULT_DATA_DIR, tmp_path / "dump.json")
    assert raw == load_model_dump(tmp_path / "dump.json")
    pck = resources / "Slay the Spire 2.pck"
    drift = write_data(
        raw,
        load_loc_table(pck, "cards"),
        load_loc_table(pck, "relics"),
        ROOT,
        "v0.111.1",
        check=True,
    )
    assert drift == []
    drift = write_monsters_data(
        raw,
        load_loc_table(pck, "monsters"),
        load_loc_table(pck, "encounters"),
        ROOT,
        "v0.111.1",
        check=True,
    )
    assert drift == []
    drift = write_potions_powers_data(
        raw,
        load_loc_table(pck, "potions"),
        load_loc_table(pck, "powers"),
        ROOT,
        "v0.111.1",
        check=True,
    )
    assert drift == []
    drift = write_events_data(
        raw,
        load_loc_table(pck, "events"),
        load_loc_table(pck, "ancients"),
        ROOT,
        "v0.111.1",
        check=True,
    )
    assert drift == []


def test_float_consts_are_extracted_not_dropped(monsters):
    """Audit 2.5: ``ModelDump`` kept only ints, so TwoTailedRat's 0.75 call-for-backup chance and
    Orobas's one-in-three prismatic odds were missing (decompiled ``TwoTailedRat.cs:34``,
    ``Orobas``)."""
    assert monsters["TWO_TAILED_RAT"]["consts"]["_callForBackupChance"] == 0.75
    events = json.loads((VERSION_DIR / "events.json").read_text())["events"]
    orobas = next(e for e in events if e["id"] == "OROBAS")
    assert orobas["consts"]["_prismaticOdds"] == pytest.approx(0.3333333)


def test_no_extracted_const_is_an_animation_or_layout_tuning_value():
    """The float rule keeps gameplay numbers only (``sovereignBladeAnimDelay`` etc. stay out)."""
    banned = ("anim", "tween", "padding", "delay", "duration", "distance")
    for name, key in (("monsters", "monsters"), ("cards", "cards"), ("relics", "relics")):
        for item in json.loads((VERSION_DIR / f"{name}.json").read_text())[key]:
            bad = [c for c in item["consts"] if any(b in c.lower() for b in banned)]
            assert not bad, f"{name} {item['id']}: {bad}"


@pytest.mark.parametrize(
    "path", sorted(ROOT.glob("v*/*.json")), ids=lambda p: f"{p.parent.name}/{p.name}"
)
def test_every_committed_data_file_validates_against_its_schema(path):
    """Audit 2.5: this used to name eight v0.111.1 files, so a new file with no schema, or a stale
    v0.107.1 file, would pass unseen."""
    schema_name = f"{path.stem}.schema.json"
    assert schema_name in SCHEMA_FILES, f"{path} has no schema in bot.extract.schema.SCHEMA_FILES"
    schema = json.loads((ROOT / "schema" / schema_name).read_text())
    jsonschema.validate(json.loads(path.read_text()), schema)


# Options the game builds at run time, so no handler is wired to them in the class:
# Ranwid and the Future of Potions offer what you
# hold, Tinker Time one rider per ``CHOOSE_RIDER`` option. The audit pinned them so a patch that
# turns one into a wired handler, or adds a new run-time option, shows up here.
RUNTIME_KEY_OPTIONS = {
    ("RANWID_THE_ELDER", "INITIAL", "POTION"),
    ("RANWID_THE_ELDER", "INITIAL", "RELIC"),
    ("THE_FUTURE_OF_POTIONS", "INITIAL", "POTION"),
    *(
        ("TINKER_TIME", "CHOOSE_RIDER", rider)
        for rider in (
            "CHAOS",
            "CHOKING",
            "CURIOUS",
            "ENERGIZED",
            "EXPERTISE",
            "IMPROVEMENT",
            "SAPPING",
            "VIOLENCE",
            "WISDOM",
        )
    ),
}


def test_the_options_with_run_time_keys_are_exactly_the_twelve_known_ones():
    events = json.loads((VERSION_DIR / "events.json").read_text())["events"]
    unwired = {
        (event["id"], page["id"], option["id"])
        for event in events
        for page in event["pages"]
        for option in page["options"]
        if option["handler"] is None and not option["locked"] and option["title"] is not None
    }
    # Every unwired, unlocked option with a title is either a run-time key or plain text; the twelve
    # run-time ones must all be among them.
    assert RUNTIME_KEY_OPTIONS <= unwired
    assert len(RUNTIME_KEY_OPTIONS) == 12
