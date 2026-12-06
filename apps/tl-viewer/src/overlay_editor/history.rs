//! Undo and redo by snapshots. Widgets are small, so every step keeps a
//! whole copy.

use std::collections::VecDeque;

/// Most undo steps kept; older ones are dropped.
pub const LIMIT: usize = 100;

/// Snapshots before and after the current state.
pub struct History<T> {
    undo: VecDeque<T>,
    redo: Vec<T>,
    current: T,
    /// Changes recorded with the same key one after the other become one
    /// step (typing into one field, nudging one element).
    key: Option<u64>,
    limit: usize,
}

impl<T: Clone + PartialEq> History<T> {
    pub fn new(state: T) -> Self {
        Self::with_limit(state, LIMIT)
    }

    pub fn with_limit(state: T, limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            current: state,
            key: None,
            limit: limit.max(1),
        }
    }

    /// The last recorded state.
    pub fn current(&self) -> &T {
        &self.current
    }

    /// Record `state` as a completed change. Nothing happens when it equals
    /// the current state. With the same `key` as the change before, it
    /// replaces that change instead of adding a step. Returns whether
    /// anything was recorded.
    pub fn record(&mut self, state: &T, key: Option<u64>) -> bool {
        if *state == self.current {
            return false;
        }
        if key.is_none() || key != self.key {
            self.undo.push_back(self.current.clone());
            while self.undo.len() > self.limit {
                self.undo.pop_front();
            }
        }
        self.current = state.clone();
        self.key = key;
        self.redo.clear();
        true
    }

    /// Go back one step; returns the state to show.
    pub fn undo(&mut self) -> Option<&T> {
        let prev = self.undo.pop_back()?;
        self.redo.push(std::mem::replace(&mut self.current, prev));
        self.key = None;
        Some(&self.current)
    }

    /// Go forward one step; returns the state to show.
    pub fn redo(&mut self) -> Option<&T> {
        let next = self.redo.pop()?;
        self.undo
            .push_back(std::mem::replace(&mut self.current, next));
        self.key = None;
        Some(&self.current)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_walk_the_steps() {
        let mut h = History::new(0);
        assert!(!h.can_undo() && !h.can_redo());
        assert!(h.record(&1, None));
        assert!(h.record(&2, None));
        assert!(!h.record(&2, None), "an unchanged state is no step");
        assert_eq!(h.undo(), Some(&1));
        assert_eq!(h.undo(), Some(&0));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some(&1));
        assert_eq!(h.redo(), Some(&2));
        assert_eq!(h.redo(), None);
        assert_eq!(*h.current(), 2);
    }

    #[test]
    fn a_new_change_clears_redo() {
        let mut h = History::new(0);
        h.record(&1, None);
        h.undo();
        assert!(h.can_redo());
        h.record(&5, None);
        assert!(!h.can_redo());
        assert_eq!(h.undo(), Some(&0));
    }

    #[test]
    fn changes_with_the_same_key_are_one_step() {
        let mut h = History::new(String::new());
        for s in ["a", "ab", "abc"] {
            h.record(&s.to_string(), Some(7));
        }
        // Another key starts a new step.
        h.record(&"abc!".to_string(), Some(8));
        assert_eq!(h.undo().map(String::as_str), Some("abc"));
        assert_eq!(h.undo().map(String::as_str), Some(""));
        assert!(!h.can_undo());
    }

    #[test]
    fn undo_ends_coalescing() {
        let mut h = History::new(0);
        h.record(&1, Some(1));
        h.record(&2, Some(1));
        h.undo();
        // The same key after an undo is a new step.
        h.record(&3, Some(1));
        assert_eq!(h.undo(), Some(&0));
    }

    #[test]
    fn changes_without_a_key_are_never_merged() {
        let mut h = History::new(0);
        h.record(&1, None);
        h.record(&2, None);
        assert_eq!(h.undo(), Some(&1));
    }

    #[test]
    fn the_oldest_steps_are_dropped_at_the_limit() {
        let mut h = History::new(0);
        for i in 1..=150 {
            h.record(&i, None);
        }
        let mut steps = 0;
        while h.undo().is_some() {
            steps += 1;
        }
        assert_eq!(steps, LIMIT);
        assert_eq!(*h.current(), 150 - LIMIT as i32);
    }
}
