//! A pile of cards in a fight: draw, hand, discard, exhaust or the play pile.
//!
//! Part of the combat core (`combat` owns five of these). Index 0 is the top of the pile, as in
//! the game (`CardPile.cs`: `MoveToTopInternal` inserts at 0, `AddInternal` appends at the bottom).

use crate::card::CardInstance;

/// Most cards the hand can hold (`CardPile.MaxCardsInHand`, `CardPile.cs:21`).
pub const MAX_HAND: usize = 10;

/// Which pile of a fight (`PileType`, without `None` and `Deck`, which are outside combat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PileKind {
    /// Cards still to be drawn; index 0 is drawn next.
    Draw,
    /// Cards the player can play.
    Hand,
    /// Played and flushed cards, shuffled back into the draw pile when it runs out.
    Discard,
    /// Cards removed for the rest of the fight.
    Exhaust,
    /// A card between leaving the hand and reaching its result pile.
    Play,
}

/// An ordered list of cards; index 0 is the top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pile {
    cards: Vec<CardInstance>,
}

impl Pile {
    /// An empty pile.
    pub fn new() -> Self {
        Pile::default()
    }

    /// The cards, top first.
    pub fn cards(&self) -> &[CardInstance] {
        &self.cards
    }

    /// Number of cards.
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// True if there are no cards.
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Adds a card under all others (`CardPilePosition.Bottom`).
    pub fn push_bottom(&mut self, card: CardInstance) {
        self.cards.push(card);
    }

    /// Adds a card on top of all others (`CardPilePosition.Top`).
    pub fn push_top(&mut self, card: CardInstance) {
        self.cards.insert(0, card);
    }

    /// Inserts a card so it ends at `index` from the top, 0 being the top and `len` the bottom
    /// (`CardPile.AddInternal(card, index)`, as `CardPilePosition.Random` picks it).
    pub fn insert_at(&mut self, index: usize, card: CardInstance) {
        self.cards.insert(index.min(self.cards.len()), card);
    }

    /// Removes and returns the top card, if any.
    pub fn take_top(&mut self) -> Option<CardInstance> {
        if self.cards.is_empty() {
            None
        } else {
            Some(self.cards.remove(0))
        }
    }

    /// Removes and returns the card at an index, or `None` if it is out of range.
    pub fn remove_at(&mut self, index: usize) -> Option<CardInstance> {
        (index < self.cards.len()).then(|| self.cards.remove(index))
    }

    /// Removes every card and returns them in order.
    pub fn take_all(&mut self) -> Vec<CardInstance> {
        std::mem::take(&mut self.cards)
    }

    /// Mutable access for shuffles that reorder the pile in place.
    pub(crate) fn cards_mut(&mut self) -> &mut Vec<CardInstance> {
        &mut self.cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uid: u32) -> CardInstance {
        CardInstance {
            def: 0,
            upgrade: 0,
            uid,
        }
    }

    #[test]
    fn index_zero_is_the_top_and_bottom_pushes_go_last() {
        let mut p = Pile::new();
        p.push_bottom(card(1));
        p.push_bottom(card(2));
        p.push_top(card(3));
        let uids: Vec<u32> = p.cards().iter().map(|c| c.uid).collect();
        assert_eq!(uids, vec![3, 1, 2]);
        assert_eq!(p.take_top().unwrap().uid, 3);
    }

    #[test]
    fn taking_from_an_empty_pile_or_past_the_end_gives_none() {
        let mut p = Pile::new();
        assert!(p.take_top().is_none());
        assert!(p.remove_at(0).is_none());
        p.push_bottom(card(1));
        assert!(p.remove_at(1).is_none());
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn hand_limit_is_ten() {
        assert_eq!(MAX_HAND, 10);
    }
}
