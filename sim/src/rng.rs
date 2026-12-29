//! The game's random number generator, copied bit for bit.
//!
//! Sits at the bottom of the simulator: every shuffle and every random choice in `combat` draws
//! from an [`Rng`] built here. The game seeds a run from a string and gives each purpose its own
//! stream (`shuffle`, `monster_ai`, ...), so an identical seed gives the sim and the real game the
//! same draw order. `tests/rng_matches_game.rs` checks every function against vectors produced by
//! the game's own DLL (`tools/RngVectors`).
//!
//! Sources, all in the decompiled game (`MegaCrit.Sts2.Core.*`): `Random/MegaRandom.cs`,
//! `Random/Rng.cs`, `Helpers/StringHelper.cs`, `Extensions/ListExtensions.cs`,
//! `Runs/RunRngSet.cs`.

use std::cmp::Ordering;
use std::fmt;

use xxhash_rust::xxh64::xxh64;

/// Why a run seed or a serialized stream could not be turned into a generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RngError {
    /// Seed strings starting with `"old"` use a legacy path in the game
    /// (`RunRngSet.cs:104-121`), which the sim does not copy.
    LegacySeed(String),
    /// A serialized state word that is not a decimal `u64`.
    BadState(String),
    /// A stream the snapshot should hold but does not.
    MissingStream(String),
}

impl fmt::Display for RngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RngError::LegacySeed(s) => {
                write!(f, "legacy 'old' seed strings are unsupported: {s:?}")
            }
            RngError::BadState(s) => write!(f, "not a decimal u64 RNG state word: {s:?}"),
            RngError::MissingStream(s) => write!(f, "the snapshot has no RNG stream {s:?}"),
        }
    }
}

impl std::error::Error for RngError {}

/// xxHash64 of the UTF-8 bytes with seed 0 (`StringHelper.GetDeterministicHashCode`).
pub fn deterministic_hash(s: &str) -> u64 {
    xxh64(s.as_bytes(), 0)
}

/// Turns a CamelCase name into snake_case the way the game does (`StringHelper.SnakeCase`).
///
/// The game's regex `([A-Za-z0-9]|\G(?!^))([A-Z])` -> `$1_$2` puts an underscore before an
/// uppercase letter that follows a letter or digit, or that directly follows the previous match
/// (the `\G` branch). Runs of capitals therefore get an underscore before each one (`ABC`
/// becomes `a_b_c`).
pub fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.trim().chars().collect();
    let mut out = String::with_capacity(chars.len() + 4);
    let mut i = 0;
    // `last_end` is where the previous match ended, for the `\G(?!^)` alternative.
    let mut last_end: Option<usize> = None;
    while i < chars.len() {
        let first_ok = chars[i].is_ascii_alphanumeric();
        let upper_next = i + 1 < chars.len() && chars[i + 1].is_ascii_uppercase();
        if first_ok && upper_next {
            out.push(chars[i]);
            out.push('_');
            out.push(chars[i + 1]);
            i += 2;
            last_end = Some(i);
            continue;
        }
        // `\G(?!^)` matches at the end of the previous match, then needs an uppercase letter.
        if last_end == Some(i) && chars[i].is_ascii_uppercase() {
            out.push('_');
            out.push(chars[i]);
            i += 1;
            last_end = Some(i);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out.to_lowercase()
}

/// The seed of a whole run from its seed string (`RunRngSet.cs:104-121`).
pub fn run_seed(seed_string: &str) -> Result<u64, RngError> {
    if seed_string.starts_with("old") {
        return Err(RngError::LegacySeed(seed_string.to_string()));
    }
    Ok(deterministic_hash(seed_string))
}

/// One seeded stream of the game's generator (`Rng` over `MegaRandom`, Xoshiro256**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    s: [u64; 4],
    counter: i32,
}

/// One step of SplitMix64, which fills the generator's state (`MegaRandom.Splitmix64`).
fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The per-run streams a fight draws from, named like `RunRngType` (`RunRngSet.cs:34-93`); each
/// one is `new Rng(runSeed, snake_case(name))` (`RunRngSet.CreateRng`, `RunRngSet.cs:139-143`).
#[derive(Debug, Clone)]
pub struct CombatRngs {
    /// Draw-pile shuffles (`shuffle`).
    pub shuffle: Rng,
    /// Random picks from a pile, e.g. True Grit's random exhaust (`combat_card_selection`).
    pub card_selection: Rng,
    /// Cards generated in combat (`combat_card_generation`).
    pub card_generation: Rng,
    /// Random enemy targets, e.g. Sword Boomerang (`combat_targets`).
    pub targets: Rng,
    /// Random energy costs (`combat_energy_costs`).
    pub energy_costs: Rng,
    /// Potions generated in a fight or by Entropic Brew and Delicate Frond
    /// (`combat_potion_generation`, `RunRngSet.CombatPotionGeneration`).
    pub potion_generation: Rng,
    /// Monster move rolls (`monster_ai`, `RunRngType.MonsterAi`): `RandomBranchState` draws its
    /// weighted pick from it.
    pub monster_ai: Rng,
    /// Unique monster HP rolls (`niche`, `RunRngType.Niche`, `CombatState.cs:241`).
    pub niche: Rng,
}

impl CombatRngs {
    /// All streams of a run seed (see [`run_seed`]).
    pub fn from_run_seed(seed: u64) -> Self {
        CombatRngs {
            shuffle: Rng::new(seed, "shuffle"),
            card_selection: Rng::new(seed, "combat_card_selection"),
            card_generation: Rng::new(seed, "combat_card_generation"),
            targets: Rng::new(seed, "combat_targets"),
            energy_costs: Rng::new(seed, "combat_energy_costs"),
            potion_generation: Rng::new(seed, "combat_potion_generation"),
            monster_ai: Rng::new(seed, "monster_ai"),
            niche: Rng::new(seed, "niche"),
        }
    }
}

/// One stream of the game's `SerializableRng` as the mod's combat snapshot writes it: the draw
/// counter and the four xoshiro words, the words as decimal strings because a JSON number cannot
/// hold a `u64`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct SerializedRng {
    /// `Rng._counter`.
    pub counter: i32,
    /// `MegaRandom._s0` to `_s3`, decimal.
    pub state: [String; 4],
}

impl SerializedRng {
    /// The stream this state describes; a word that is not a decimal `u64` is an error.
    pub fn to_rng(&self) -> Result<Rng, RngError> {
        let mut words = [0u64; 4];
        for (word, text) in words.iter_mut().zip(&self.state) {
            *word = text.parse().map_err(|_| RngError::BadState(text.clone()))?;
        }
        Ok(Rng::from_game_state(words, self.counter))
    }
}

impl CombatRngs {
    /// The fight's streams as the game stood at `SetUpCombat`, from the snapshot's `rngs` map
    /// (keys are the snake_case stream names, `RunRngSet.CreateRng`). A missing stream is an
    /// error rather than a silent reseed, because a replay from the wrong state diverges later
    /// and far from the cause.
    pub fn from_game(
        rngs: &std::collections::BTreeMap<String, SerializedRng>,
    ) -> Result<Self, RngError> {
        let get = |name: &str| -> Result<Rng, RngError> {
            rngs.get(name)
                .ok_or_else(|| RngError::MissingStream(name.to_string()))?
                .to_rng()
        };
        Ok(CombatRngs {
            shuffle: get("shuffle")?,
            card_selection: get("combat_card_selection")?,
            card_generation: get("combat_card_generation")?,
            targets: get("combat_targets")?,
            energy_costs: get("combat_energy_costs")?,
            potion_generation: get("combat_potion_generation")?,
            monster_ai: get("monster_ai")?,
            niche: get("niche")?,
        })
    }
}

impl Rng {
    /// A stream from a raw 64-bit seed (`new Rng(seed)`, `MegaRandom.Reinitialise`).
    pub fn from_seed(mut seed: u64) -> Self {
        let s = [
            splitmix64(&mut seed),
            splitmix64(&mut seed),
            splitmix64(&mut seed),
            splitmix64(&mut seed),
        ];
        Rng { s, counter: 0 }
    }

    /// A stream resumed from the game's serialized form (`Rng(SerializableRng)`, `Rng.cs:32`;
    /// `MegaRandom.Reinitialise(SerializableRng)`): the four xoshiro words and the draw counter.
    /// The mod's combat snapshot writes exactly this for each run stream, so a replay continues a
    /// stream where the game stood when the fight began.
    pub fn from_game_state(state: [u64; 4], counter: i32) -> Self {
        Rng { s: state, counter }
    }

    /// A named stream of a run: the run seed plus the hash of the name (`new Rng(seed, name)`,
    /// `Rng.cs:54-57`). The game names streams in snake_case, e.g. `"shuffle"`.
    pub fn new(seed: u64, name: &str) -> Self {
        Self::from_seed(seed.wrapping_add(deterministic_hash(name)))
    }

    /// How many values were drawn (every `Next*` call of the game's `Rng` adds one); the game saves
    /// this with the stream (`Rng._counter`).
    pub fn counter(&self) -> i32 {
        self.counter
    }

    /// The next 64 random bits (`MegaRandom.NextULongInner`).
    pub fn next_ulong(&mut self) -> u64 {
        let result = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// A float in `[0, 1)` from the top 53 bits (`MegaRandom.NextDouble`), without touching the
    /// counter: every public draw below adds its own one, as the game's `Rng` methods do.
    fn raw_double(&mut self) -> f64 {
        (self.next_ulong() >> 11) as f64 * 1.110_223_024_625_156_5e-16
    }

    /// A double in `[0, 1)` (`Rng.NextDouble`, `Rng.cs:192-196`), which counts as one draw.
    pub fn next_double(&mut self) -> f64 {
        self.counter = self.counter.wrapping_add(1);
        self.raw_double()
    }

    /// A single-precision float in `[0, 1)` (`Rng.NextFloat`, `Rng.cs:167-186`): the double is
    /// rounded to `f32`, so a value just under 1 can round up to exactly 1.0 as in the game.
    pub fn next_float(&mut self) -> f32 {
        self.counter = self.counter.wrapping_add(1);
        self.raw_double() as f32
    }

    /// A single-precision float in `[0, max)` (`Rng.NextFloat(max)`, `Rng.cs:167-186`): the double
    /// is scaled in double precision and then rounded to `f32`. A monster's random branch draws it
    /// with the sum of its weights (`RandomBranchState.GetNextState`).
    ///
    /// # Panics
    /// If `max` is negative, where the game throws `ArgumentOutOfRangeException`.
    pub fn next_float_max(&mut self, max: f32) -> f32 {
        assert!(max >= 0.0, "minimum must not be higher than maximum");
        self.counter = self.counter.wrapping_add(1);
        (self.raw_double() * f64::from(max)) as f32
    }

    /// An integer in `[min, max]` that no entry of `taken` holds, or any integer of the range when
    /// every one is taken (`Creature.SetUniqueMonsterHpValue`, `Creature.cs:375-385`). The game
    /// keeps the free values in a `HashSet<int>` built from the range, and a set that only ever has
    /// items removed enumerates in ascending order, so `NextItem` indexes that order (the vectors in
    /// `tests/rng_matches_game.rs` pin it). When nothing is free it draws `NextInt(min, max + 1)`.
    ///
    /// # Panics
    /// If `min > max`, where the game throws.
    pub fn next_unique_in_range(&mut self, min: i32, max: i32, taken: &[i32]) -> i32 {
        let free: Vec<i32> = (min..=max).filter(|v| !taken.contains(v)).collect();
        match self.next_item_index(free.len()) {
            Some(i) => free[i],
            None => self.next_int_range(min, max + 1),
        }
    }

    /// An integer in `[0, max)`. The game multiplies a float and truncates, so this is not an
    /// unbiased modulo and must stay exactly this formula (`MegaRandom.NextInner`).
    ///
    /// # Panics
    /// Never; a `max` of 0 or less returns 0, as the game's cast does.
    pub fn next_int(&mut self, max: i32) -> i32 {
        self.counter = self.counter.wrapping_add(1);
        (self.raw_double() * f64::from(max)) as i32
    }

    /// An integer in `[min, max)` (`Rng.NextInt(min, max)`).
    ///
    /// # Panics
    /// If `min >= max`, where the game throws `ArgumentOutOfRangeException`.
    pub fn next_int_range(&mut self, min: i32, max: i32) -> i32 {
        assert!(min < max, "minimum must be lower than maximum");
        self.counter = self.counter.wrapping_add(1);
        let span = i64::from(max) - i64::from(min);
        let v = (self.raw_double() * span as f64) as i64;
        (v + i64::from(min)) as i32
    }

    /// The index `Rng.NextItem` picks from a list of `len` items: `None` for an empty list
    /// without drawing, otherwise `NextInt(0, len)`, which draws even for a single item
    /// (`Rng.NextItem`, `Rng.cs:289-299`).
    pub fn next_item_index(&mut self, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        Some(self.next_int_range(0, len as i32) as usize)
    }

    /// A coin flip (`Rng.NextBool`): true when `next_int(2)` is 0.
    pub fn next_bool(&mut self) -> bool {
        self.counter = self.counter.wrapping_add(1);
        (self.raw_double() * 2.0) as i32 == 0
    }

    /// Fisher-Yates in the game's order, dependent on the starting order
    /// (`ListExtensions.UnstableShuffle`).
    pub fn unstable_shuffle<T>(&mut self, items: &mut [T]) {
        let mut n = items.len();
        while n > 1 {
            n -= 1;
            let j = self.next_int(n as i32 + 1) as usize;
            items.swap(j, n);
        }
    }

    /// Sorts, then shuffles (`ListExtensions.StableShuffle`): `List.Sort()` with the items'
    /// `CompareTo`, then [`Rng::unstable_shuffle`]. The sort is [`dotnet_sort_by`], so equal items
    /// end up where the game leaves them; they are not interchangeable, because the game tells
    /// copies apart by what the order ignores (an enchantment, a uid).
    pub fn stable_shuffle_by<T>(&mut self, items: &mut [T], cmp: impl Fn(&T, &T) -> Ordering) {
        dotnet_sort_by(items, cmp);
        self.unstable_shuffle(items);
    }

    /// [`Rng::stable_shuffle_by`] for items that are ordered by `Ord`.
    pub fn stable_shuffle<T: Ord>(&mut self, items: &mut [T]) {
        self.stable_shuffle_by(items, T::cmp);
    }
}

/// Below this many items .NET's `List.Sort` is an insertion sort (`Array.IntrosortSizeThreshold`).
const INTROSORT_SIZE_THRESHOLD: usize = 16;

/// `List<T>.Sort()` as .NET 9 runs it (`ArraySortHelper<T>.IntrospectiveSort`): an introsort that
/// is **not stable**. Up to 16 items it is an insertion sort, which keeps equal items in their
/// order; above that the quicksort partitioning moves them around, so only a port of the very
/// algorithm gives the game's order of tied cards (`tests/rng_matches_game.rs` checks it against
/// vectors from the game's runtime).
///
/// Ported from dotnet/runtime `System.Private.CoreLib/src/System/Collections/Generic/
/// ArraySortHelper.cs` (MIT licence, (c) .NET Foundation and Contributors; see `docs/CREDITS.md`).
pub fn dotnet_sort_by<T>(items: &mut [T], cmp: impl Fn(&T, &T) -> Ordering) {
    if items.len() > 1 {
        let depth_limit = 2 * (items.len().ilog2() as usize + 1);
        intro_sort(items, depth_limit, &cmp);
    }
}

fn swap_if_greater<T>(keys: &mut [T], i: usize, j: usize, cmp: &impl Fn(&T, &T) -> Ordering) {
    if cmp(&keys[i], &keys[j]) == Ordering::Greater {
        keys.swap(i, j);
    }
}

fn intro_sort<T>(mut keys: &mut [T], mut depth_limit: usize, cmp: &impl Fn(&T, &T) -> Ordering) {
    while keys.len() > 1 {
        let size = keys.len();
        if size <= INTROSORT_SIZE_THRESHOLD {
            match size {
                2 => swap_if_greater(keys, 0, 1, cmp),
                3 => {
                    swap_if_greater(keys, 0, 1, cmp);
                    swap_if_greater(keys, 0, 2, cmp);
                    swap_if_greater(keys, 1, 2, cmp);
                }
                _ => insertion_sort(keys, cmp),
            }
            return;
        }
        if depth_limit == 0 {
            heap_sort(keys, cmp);
            return;
        }
        depth_limit -= 1;
        let p = pick_pivot_and_partition(keys, cmp);
        // The pivot is in place: sort what lies right of it, then loop on the left part.
        let (left, right) = std::mem::take(&mut keys).split_at_mut(p);
        intro_sort(&mut right[1..], depth_limit, cmp);
        keys = left;
    }
}

/// Median of three, then partitions around it (`ArraySortHelper<T>.PickPivotAndPartition`).
fn pick_pivot_and_partition<T>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) -> usize {
    let hi = keys.len() - 1;
    let middle = hi >> 1;
    swap_if_greater(keys, 0, middle, cmp);
    swap_if_greater(keys, 0, hi, cmp);
    swap_if_greater(keys, middle, hi, cmp);
    // The pivot waits at `hi - 1` while the two ends close in; `left` and `right` pre-step.
    keys.swap(middle, hi - 1);
    let (mut left, mut right) = (0, hi - 1);
    while left < right {
        loop {
            left += 1;
            if cmp(&keys[left], &keys[hi - 1]) != Ordering::Less {
                break;
            }
        }
        loop {
            right -= 1;
            if cmp(&keys[hi - 1], &keys[right]) != Ordering::Less {
                break;
            }
        }
        if left >= right {
            break;
        }
        keys.swap(left, right);
    }
    if left != hi - 1 {
        keys.swap(left, hi - 1);
    }
    left
}

/// `ArraySortHelper<T>.HeapSort`, used when the recursion gets too deep.
fn heap_sort<T>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) {
    let n = keys.len();
    for i in (1..=n >> 1).rev() {
        down_heap(keys, i, n, cmp);
    }
    for i in (2..=n).rev() {
        keys.swap(0, i - 1);
        down_heap(keys, 1, i - 1, cmp);
    }
}

/// `ArraySortHelper<T>.DownHeap` (1-based heap indices, as in the game). The game holds the
/// sifted item in a local; here it is swapped down, which ends in the same array.
fn down_heap<T>(keys: &mut [T], mut i: usize, n: usize, cmp: &impl Fn(&T, &T) -> Ordering) {
    while i <= n >> 1 {
        let mut child = 2 * i;
        if child < n && cmp(&keys[child - 1], &keys[child]) == Ordering::Less {
            child += 1;
        }
        if cmp(&keys[i - 1], &keys[child - 1]) != Ordering::Less {
            break;
        }
        keys.swap(i - 1, child - 1);
        i = child;
    }
}

/// `ArraySortHelper<T>.InsertionSort`: each item moves left past the strictly greater ones.
fn insertion_sort<T>(keys: &mut [T], cmp: &impl Fn(&T, &T) -> Ordering) {
    for i in 0..keys.len() - 1 {
        let mut j = i + 1;
        while j > 0 && cmp(&keys[j], &keys[j - 1]) == Ordering::Less {
            keys.swap(j, j - 1);
            j -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snake_case_matches_the_games_regex_on_run_stream_names() {
        assert_eq!(snake_case("CombatCardSelection"), "combat_card_selection");
        assert_eq!(snake_case("Shuffle"), "shuffle");
        assert_eq!(snake_case("UpFront"), "up_front");
    }

    #[test]
    fn snake_case_of_adjacent_capitals_follows_the_regex_not_intuition() {
        // `\G(?!^)` re-anchors at the end of each match, so every capital in a run gets one.
        assert_eq!(snake_case("aBC"), "a_b_c");
        assert_eq!(snake_case("ABC"), "a_b_c");
    }

    #[test]
    fn legacy_seed_strings_are_rejected() {
        assert!(matches!(run_seed("old123"), Err(RngError::LegacySeed(_))));
        assert!(run_seed("TEST").is_ok());
    }

    #[test]
    fn same_seed_gives_the_same_stream() {
        let mut a = Rng::new(5, "shuffle");
        let mut b = Rng::new(5, "shuffle");
        assert_eq!(a.next_ulong(), b.next_ulong());
        assert_ne!(
            Rng::new(6, "shuffle").next_ulong(),
            Rng::new(5, "shuffle").next_ulong()
        );
    }

    #[test]
    fn combat_streams_use_the_game_stream_names() {
        let mut rngs = CombatRngs::from_run_seed(7);
        for (name, mut stream) in [
            ("shuffle", rngs.shuffle.clone()),
            ("combat_card_selection", rngs.card_selection.clone()),
            ("combat_card_generation", rngs.card_generation.clone()),
            ("combat_targets", rngs.targets.clone()),
            ("combat_energy_costs", rngs.energy_costs.clone()),
            ("combat_potion_generation", rngs.potion_generation.clone()),
        ] {
            let mut expected = Rng::new(7, &snake_case(&snake_to_camel(name)));
            assert_eq!(stream.next_ulong(), expected.next_ulong(), "{name}");
        }
        assert_ne!(rngs.shuffle.next_ulong(), rngs.targets.next_ulong());
    }

    fn snake_to_camel(s: &str) -> String {
        s.split('_')
            .map(|w| w[..1].to_uppercase() + &w[1..])
            .collect()
    }
}
