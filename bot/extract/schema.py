"""The shape of ``data/<version>/``: cards, relics, potions, powers, events, monsters, and more.

Sits in the middle of the offline data flow (decompiled game -> ModelDump -> **this schema** ->
``data/<version>/`` -> simulator and models). Pydantic is the single source of truth: the JSON
Schema files under ``data/schema/`` are generated from these models (``write_json_schemas``), and
a test fails if they drift.

Enum values are copied from the game's own enums (``MegaCrit.Sts2.Core.Entities.Cards``,
``.Relics``, ``.Monsters``, ``.Powers``, ``.Potions`` and ``.Events``) and kept as ``Literal`` sets
on purpose: a patch that adds a value then fails validation and names it (the item too, since
``bot.extract.output.build_items``). That is the early warning the patch pipeline (plan Phase 7)
relies on.
Var kinds stay free strings, because a new var class is expected and is reviewed by a test.

Numbers that live in effect code rather than in ``CanonicalVars`` are not here (a hook-body literal
such as Paper Phrog's 0.25). ``overrides`` names the hooks so the simulator step (4.2, 4.3) knows
which items need hand-written effects. ``TODO(4.2)``: formulas of ``Calculated*`` vars are code.

Monsters (step 2.3a) carry one move graph and a list of Ascension variants. The graph has the same
shape at every Ascension (the transform asserts it); only numbers change, so they live in
``MonsterVariant``. To read a monster at Ascension ``a``, take the variant with the largest
``min_ascension`` that is ``<= a``. Branch conditions and some weights are C# lambdas that cannot
be run without a fight, so they are a ``LambdaRef``: what the lambda reads, not what it means.
``TODO(4.3)``: translate those conditions and the ``computed`` intent fields by hand.

Potions and powers (step 2.3b) follow the relic pattern: the class's own numbers in ``vars``, the
hooks it overrides in ``overrides``. Their effects (``OnUse``, the power hooks) are code, so
numbers written in them are not here (``TODO(4.3)``). A power's ``type`` and ``stack_type`` are read
from the canonical instance, so the two powers whose ``StackType`` reads state (``MonologuePower``,
``ShrinkPower``) report the canonical value and name the member in ``overrides``.

Events (step 2.3c) are described, not run: an event's options come from a live run and its outcomes
are ``async`` code, so the data is the pages and options from the rules text, plus what each
handler method touches (``commands``, ``references``), the way a monster branch condition is a
``LambdaRef``. ``EventPageOption.handler`` is a best-effort link between an option and the method it
runs. Which events an act can roll lives in ``EventPools`` (inside ``events.json``), not in ``Act``.
``TODO(6.2)``: unlock and epoch gating of events is not extracted.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field

SCHEMA_VERSION = 1

# CardType.cs, CardRarity.cs, TargetType.cs, CardKeyword.cs, CardTag.cs, OrbEvokeType.cs
CardType = Literal["None", "Attack", "Skill", "Power", "Status", "Curse", "Quest"]
CardRarity = Literal[
    "None", "Basic", "Common", "Uncommon", "Rare", "Ancient", "Event", "Token", "Status", "Curse",
    "Quest",
]  # fmt: skip
TargetType = Literal[
    "None", "Self", "AnyEnemy", "AllEnemies", "RandomEnemy", "AnyPlayer", "AnyAlly", "AllAllies",
    "TargetedNoCreature", "Osty",
]  # fmt: skip
CardKeyword = Literal["Exhaust", "Ethereal", "Innate", "Unplayable", "Retain", "Sly", "Eternal"]
CardTag = Literal["Strike", "Defend", "Minion", "OstyAttack", "Shiv"]
OrbEvokeType = Literal["None", "Front", "All"]
# RelicRarity.cs
RelicRarity = Literal["None", "Starter", "Common", "Uncommon", "Rare", "Shop", "Event", "Ancient"]
# PotionRarity.cs, PotionUsage.cs (MegaCrit.Sts2.Core.Entities.Potions)
PotionRarity = Literal["None", "Common", "Uncommon", "Rare", "Event", "Token"]
PotionUsage = Literal["None", "CombatOnly", "AnyTime", "Automatic"]
# PowerType.cs, PowerStackType.cs, PowerInstanceType.cs (MegaCrit.Sts2.Core.Entities.Powers)
PowerType = Literal["None", "Buff", "Debuff"]
PowerStackType = Literal["None", "Counter", "Single"]
PowerInstanceType = Literal["None", "Instanced", "InstancedPerApplier"]
# EventLayoutType.cs (MegaCrit.Sts2.Core.Events)
EventLayoutType = Literal["Default", "Combat", "Ancient", "Custom"]
EventKind = Literal["event", "ancient"]
# IntentType.cs (MegaCrit.Sts2.Core.MonsterMoves.Intents)
IntentType = Literal[
    "Attack", "Buff", "Debuff", "DebuffStrong", "Defend", "Escape", "Heal", "Hidden", "Summon",
    "Sleep", "Stun", "StatusCard", "CardDebuff", "DeathBlow", "Unknown",
]  # fmt: skip
# MoveRepeatType.cs
MoveRepeatType = Literal["CanRepeatForever", "CanRepeatXTimes", "CannotRepeat", "UseOnlyOnce"]
# RoomType.cs
RoomType = Literal[
    "Unassigned", "Monster", "Elite", "Boss", "Treasure", "Shop", "Event", "RestSite", "Map",
]  # fmt: skip
# EncounterTag.cs
EncounterTag = Literal[
    "None", "Burrower", "Chomper", "Nibbit", "Shrinker", "Slimes", "Thieves", "Workers", "Crawler",
    "Mushroom", "Knights", "Scrolls", "Seapunk", "Slugs", "Exoskeletons", "Jaxfruit",
]  # fmt: skip
# CardMultiplayerConstraint.cs, in snake case
Multiplayer = Literal["any", "multiplayer_only", "singleplayer_only"]
Character = Literal["ironclad", "silent", "regent", "necrobinder", "defect"]

# Var classes seen in v0.107.1 and v0.111.1 (``MegaCrit.Sts2.Core.Localization.DynamicVars``). A
# test pins this list so a new class in a patch shows up in review.
KNOWN_VAR_KINDS = frozenset(
    {
        "BlockVar", "CalculatedBlockVar", "CalculatedDamageVar", "CalculatedVar",
        "CalculationBaseVar", "CalculationExtraVar", "CardsVar", "DamageVar", "DynamicVar",
        "EnergyVar", "ExtraDamageVar", "ForgeVar", "GoldVar", "HealVar", "HpLossVar", "IntVar",
        "MaxHpVar", "OstyDamageVar", "PowerVar", "RepeatVar", "StarsVar", "StringVar", "SummonVar",
    }
)  # fmt: skip

Number = int | float


class _Model(BaseModel):
    """Base: reject unknown fields, so a field added by the extractor must be added here."""

    model_config = ConfigDict(extra="forbid")


class Var(_Model):
    """One ``DynamicVar``: a named number a card or relic uses (damage, block, a power amount)."""

    name: str
    kind: str
    base: Number
    power: str | None = None  # the power class for ``PowerVar``, for example "VulnerablePower"
    text: str | None = None  # ``StringVar`` only: a table:key stub, the number is meaningless


class Cost(_Model):
    """An energy or star cost. ``energy`` is None when the card has no printed number (X, or -1)."""

    energy: int | None
    x: bool


class CardUpgrade(_Model):
    """The card after upgrade level ``level`` (every card today has at most one level)."""

    level: int
    cost: Cost
    star_cost: Cost | None
    keywords: list[CardKeyword]
    vars: list[Var]


class Text(_Model):
    """English rules text from the ``.pck``, with SmartFormat placeholders left unfilled."""

    title: str | None
    description: str | None
    title_key: str
    description_key: str


class RelicText(Text):
    """Relic text also has flavor text."""

    flavor: str | None


class Source(_Model):
    """Where the data came from, so a stale file can be told apart from a fresh one."""

    sts2_sha256: str
    extractor: str


class Card(_Model):
    """One card as the game defines it (``ModelDb.AllCards``)."""

    id: str
    class_name: str
    pool: str
    character: Character | None
    # Position in the pool's ``GenerateAllCards`` order, which combat card generation draws from
    # (not id order). Optional so data extracted before ModelDump 6 still validates.
    pool_index: int | None = None
    type: CardType
    rarity: CardRarity
    target: TargetType
    cost: Cost
    star_cost: Cost | None
    keywords: list[CardKeyword]
    tags: list[CardTag]
    vars: list[Var]
    upgrades: list[CardUpgrade]
    # Upgradable but ``OnUpgrade`` is not overridden: the upgrade is applied inside ``OnPlay``
    # (Armaments, Cascade, ...), so ``upgrades`` shows no change. The simulator must special-case.
    upgrade_in_effect_code: bool
    overrides: list[str]
    consts: dict[str, Number]
    multiplayer: Multiplayer
    generated_in_combat: bool
    generated_by_modifiers: bool
    gains_block: bool
    orb_evoke_type: OrbEvokeType
    deprecated: bool
    text: Text


class Relic(_Model):
    """One relic as the game defines it (``ModelDb.AllRelics``)."""

    id: str
    class_name: str
    pool: str
    character: Character | None
    rarity: RelicRarity
    merchant_cost: int | None  # None for relics that are never sold (the game uses 999999999)
    allowed_in_shops: bool
    stackable: bool
    used_up: bool
    show_counter: bool
    has_upon_pickup_effect: bool
    spawns_pets: bool
    adds_pet: bool
    vars: list[Var]
    overrides: list[str]
    consts: dict[str, Number]
    deprecated: bool
    text: RelicText


class EnchantmentText(_Model):
    """Rules text from the ``enchantments`` table."""

    title: str | None
    description: str | None
    extra_card_text: str | None
    title_key: str
    description_key: str


class Potion(_Model):
    """One potion as the game defines it (``ModelDb.AllPotions``, minus the mock potion)."""

    id: str
    class_name: str
    pool: str
    # Position in the pool's ``GenerateAllPotions`` order, which potion generation draws from (not
    # id order). Optional so data extracted before ModelDump 7 still validates.
    pool_index: int | None = None
    character: Character | None
    rarity: PotionRarity
    usage: PotionUsage
    target: TargetType
    can_be_generated_in_combat: bool  # PotionModel.CanBeGeneratedInCombat (PotionModel.cs:159)
    vars: list[Var]
    overrides: list[str]
    consts: dict[str, Number]
    deprecated: bool
    text: Text


class PowerText(_Model):
    """Rules text from the ``powers`` table. Internal powers may have none of it."""

    title: str | None
    description: str | None
    smart_description: str | None  # the text with the live amount filled in (PowerModel.cs:57)
    remote_description: str | None  # shown for a power on another player (PowerModel.cs:71)
    title_key: str
    description_key: str


class Power(_Model):
    """One power as the game defines it (every concrete ``PowerModel``, minus mocks)."""

    id: str
    class_name: str
    type: PowerType
    stack_type: PowerStackType
    instance_type: PowerInstanceType
    allow_negative: bool  # PowerModel.AllowNegative (PowerModel.cs:238)
    scale_in_multiplayer: bool  # PowerModel.ShouldScaleInMultiplayer (PowerModel.cs:342)
    vars: list[Var]
    overrides: list[str]
    consts: dict[str, Number]
    text: PowerText


class Enchantment(_Model):
    """One enchantment as the game defines it (every concrete ``EnchantmentModel``, minus mocks)."""

    id: str
    class_name: str
    vars: list[Var]
    # Hook overrides (``EnchantDamageAdditive``, ``OnPlay``, ``AfterCardPlayed``, ...): the signal
    # for which mechanics the simulator must model. Behaviour is code, not data.
    overrides: list[str]
    consts: dict[str, Number]
    deprecated: bool
    # Title and description come from the ``enchantments`` table; ``extra_card_text`` is the line a
    # card shows while the enchantment is active (only some enchantments have one).
    text: EnchantmentText


class LambdaRef(_Model):
    """A C# lambda or method we cannot run: what its IL touches, not what it means."""

    method: str  # for example "<GenerateMoveStateMachine>b__12_0"
    reads: list[str]  # fields, properties and methods it touches, for example "Nibbit.get_IsFront"
    literals: list[str | Number]


class Intent(_Model):
    """One ``AbstractIntent`` of a move, at one Ascension."""

    type: IntentType  # the game's IntentType, not the class name
    class_name: str  # SingleAttackIntent and MultiAttackIntent are both Attack
    damage: int | None  # attack and death-blow intents only
    repeats: int | None  # attack intents; 1 for a single attack
    card_count: int | None  # StatusIntent.CardCount
    computed: list[str]  # fields whose lambda threw (``damage``, ``repeats``): fill in by hand


class MoveNode(_Model):
    """A ``MoveState``: a move the monster performs."""

    kind: Literal["move"]
    id: str
    title: str | None  # best effort from the .pck: move keys do not always equal state ids
    follow_up: (
        str | None
    )  # None: back to the initial state (MonsterMoveStateMachine.FindNextMoveState)
    must_perform_once: bool
    effect: LambdaRef | None  # IL scan of the move's perform method: a hint for the simulator


class RandomBranch(_Model):
    """One weighted choice of a ``RandomBranchState`` (RandomBranchState.AddBranch)."""

    to: str
    weight: float | None  # None when the weight lambda reads combat state
    weight_lambda: LambdaRef | None  # set only when ``weight`` is None
    repeat: MoveRepeatType
    max_times: int | None  # ``CanRepeatXTimes`` only
    cooldown: int


class RandomNode(_Model):
    """A ``RandomBranchState``: picks the next move by weight."""

    kind: Literal["random"]
    id: str
    branches: list[RandomBranch]


class ConditionalBranch(_Model):
    """One entry of a ``ConditionalBranchState``."""

    to: str
    condition: LambdaRef | None  # None: always true (ConditionalBranch.Evaluate with no lambda)


class ConditionalNode(_Model):
    """A ``ConditionalBranchState``: the first branch whose condition is true wins, in order."""

    kind: Literal["conditional"]
    id: str
    branches: list[ConditionalBranch]


GraphNode = Annotated[MoveNode | RandomNode | ConditionalNode, Field(discriminator="kind")]


class MoveGraph(_Model):
    """A monster's ``MonsterMoveStateMachine``, the same at every Ascension."""

    initial: str
    states: list[GraphNode]  # sorted by id


class HpRange(_Model):
    """``MinInitialHp`` and ``MaxInitialHp``."""

    min: int
    max: int


class MonsterVariant(_Model):
    """Values from ``min_ascension`` up to the next variant's."""

    min_ascension: int
    hp: HpRange
    numbers: dict[str, Number]  # the class's own int, decimal and float properties (ButtDamage)
    intents: dict[str, list[Intent]]  # move id -> intents


class MonsterText(_Model):
    """Display name from the ``monsters`` table; summons and test monsters may have none."""

    name: str | None
    name_key: str


class Monster(_Model):
    """One monster as the game defines it."""

    id: str
    class_name: str
    in_act_pool: bool  # False for summons, event and test monsters: not in ``ModelDb.Monsters``
    graph: MoveGraph
    # First has min_ascension 0; each differs from the one before. Never empty: the diff and the sim
    # read ``variants[0]``.
    variants: list[MonsterVariant] = Field(min_length=1)
    overrides: list[str]
    consts: dict[str, Number]
    text: MonsterText


class GoldVariant(_Model):
    """Gold reward range from ``min_ascension`` up (Poverty, A3, scales it by 0.75)."""

    min_ascension: int
    min: int
    max: int


class Lineup(_Model):
    """One way an encounter can fill its slots."""

    monsters: list[tuple[str, str | None]]  # (monster id, slot name), in spawn order


class EncounterText(_Model):
    """Encounter title from the ``encounters`` table."""

    title: str | None
    title_key: str


class Encounter(_Model):
    """One encounter as the game defines it (every concrete ``EncounterModel``)."""

    id: str
    class_name: str
    in_act_pool: bool  # False for event-only encounters: not in ``ModelDb.AllEncounters``
    room_type: RoomType
    is_weak: bool
    tags: list[EncounterTag]
    slots: list[str]
    possible_monsters: list[str]  # sorted monster ids, all present in monsters.json
    gives_rewards: bool
    gold: list[GoldVariant] = Field(min_length=1)
    lineups: list[Lineup] | None  # distinct lineups over seeded Rngs; None if it needs run state
    overrides: list[str]
    consts: dict[str, Number]
    text: EncounterText


class Act(_Model):
    """One act: which encounters it can roll, split as ``ActModel.All*Encounters`` splits them."""

    id: str
    class_name: str
    deprecated: bool
    number_of_weak_encounters: int
    weak: list[str]
    regular: list[str]
    elite: list[str]
    boss: list[str]
    boss_discovery_order: list[str]


class CardsFile(_Model):
    """``data/<version>/cards.json``."""

    schema_version: int
    game_version: str
    source: Source
    cards: list[Card]


class RelicsFile(_Model):
    """``data/<version>/relics.json``."""

    schema_version: int
    game_version: str
    source: Source
    relics: list[Relic]


class EventRefs(_Model):
    """Model ids a piece of event code names, by kind (generic arguments such as ``Relic<T>()``)."""

    relics: list[str]
    cards: list[str]
    potions: list[str]
    powers: list[str]
    encounters: list[str]
    enchantments: list[str]
    afflictions: list[str]


class EventHandler(_Model):
    """One method of an event class that runs when an option is chosen: what it touches."""

    name: str  # for example "LetGo"
    commands: list[str]  # ``*Cmd`` calls, for example "CardCmd.Upgrade"
    references: EventRefs


class EventPageOption(_Model):
    """One option of an event page, from the ``<ID>.pages.<PAGE>.options.<OPT>`` rules text."""

    id: str  # the option name, for example "LET_GO"
    key: str  # the full rules-text key prefix
    title: str | None
    description: str | None
    locked: bool  # the name ends in ``_LOCKED``: shown greyed out when the event cannot offer it
    handler: str | None  # the handler method it runs, or None (no handler found)


class EventPage(_Model):
    """One page of an event: INITIAL, or one the handlers move to (``SetEventState``)."""

    id: str
    description_key: str
    description: str | None
    options: list[EventPageOption]


class EventText(_Model):
    """The event's title (``events`` table) or, for an ancient, its epithet (``ancients`` table)."""

    title: str | None
    title_key: str
    epithet: str | None


class Event(_Model):
    """One event or ancient as the game defines it (every concrete ``EventModel``, minus mocks)."""

    id: str
    class_name: str
    kind: EventKind
    loc_table: str  # "events", or "ancients" for an ancient
    is_shared: bool  # EventModel.IsShared: a multiplayer vote, not "in the shared event list"
    layout_type: EventLayoutType
    deprecated: bool
    in_pool: bool  # False when no act and no shared list holds it (TheArchitect, deprecated)
    canonical_encounter: str | None  # the encounter id for events that start a fight
    vars: list[Var]
    overrides: list[str]
    consts: dict[str, Number]
    is_allowed: LambdaRef | None  # IL hint of ``IsAllowed(IRunState)``; None when not overridden
    # Everything the class touches, including methods no option is wired to (FakeMerchant starts its
    # fight from one), so ``handlers`` alone would lose it. A superset of every handler's.
    commands: list[str]
    references: EventRefs
    pages: list[EventPage]
    handlers: list[EventHandler]
    offers: list[str]  # ancients: the relic ids they can offer
    text: EventText


class ActEventPool(_Model):
    """The events and ancients one act can roll (``ActModel.AllEvents`` and ``AllAncients``)."""

    act: str
    events: list[str]
    ancients: list[str]


class EventPools(_Model):
    """Where each event can appear. Shared events join every act (``ActModel.GenerateRooms``)."""

    acts: list[ActEventPool]
    shared_events: list[str]  # ModelDb.AllSharedEvents
    shared_ancients: list[str]  # ModelDb.AllSharedAncients


class EventsFile(_Model):
    """``data/<version>/events.json``."""

    schema_version: int
    game_version: str
    source: Source
    events: list[Event]
    pools: EventPools


class PotionsFile(_Model):
    """``data/<version>/potions.json``."""

    schema_version: int
    game_version: str
    source: Source
    potions: list[Potion]


class PowersFile(_Model):
    """``data/<version>/powers.json``."""

    schema_version: int
    game_version: str
    source: Source
    powers: list[Power]


class EnchantmentsFile(_Model):
    """``data/<version>/enchantments.json``."""

    schema_version: int
    game_version: str
    source: Source
    enchantments: list[Enchantment]


class MonstersFile(_Model):
    """``data/<version>/monsters.json``."""

    schema_version: int
    game_version: str
    source: Source
    monsters: list[Monster]


class EncountersFile(_Model):
    """``data/<version>/encounters.json``."""

    schema_version: int
    game_version: str
    source: Source
    encounters: list[Encounter]


class ActsFile(_Model):
    """``data/<version>/acts.json``."""

    schema_version: int
    game_version: str
    source: Source
    acts: list[Act]


SCHEMA_FILES: dict[str, type[_Model]] = {
    "cards.schema.json": CardsFile,
    "relics.schema.json": RelicsFile,
    "potions.schema.json": PotionsFile,
    "powers.schema.json": PowersFile,
    "enchantments.schema.json": EnchantmentsFile,
    "events.schema.json": EventsFile,
    "monsters.schema.json": MonstersFile,
    "encounters.schema.json": EncountersFile,
    "acts.schema.json": ActsFile,
}


# ``Lineup.monsters`` uses ``prefixItems``, which only draft 2019-09+ validators understand.
JSON_SCHEMA_DIALECT = "https://json-schema.org/draft/2020-12/schema"


def json_schema_text(model: type[_Model]) -> str:
    """The JSON Schema of ``model`` as the text committed under ``data/schema/``."""
    body = {"$schema": JSON_SCHEMA_DIALECT, **model.model_json_schema()}
    return json.dumps(body, indent=1, sort_keys=True) + "\n"


def write_json_schemas(directory: Path) -> list[Path]:
    """Write every file of ``SCHEMA_FILES`` into ``directory``."""
    directory.mkdir(parents=True, exist_ok=True)
    paths = []
    for name, model in SCHEMA_FILES.items():
        path = directory / name
        path.write_text(json_schema_text(model))
        paths.append(path)
    return paths
