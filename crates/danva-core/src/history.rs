//! Snapshot-based undo/redo. Small documents make this simple and reliable.

use crate::document::Document;

#[derive(Clone, Debug)]
pub struct History {
    past: Vec<Document>,
    future: Vec<Document>,
    limit: usize,
}

impl History {
    pub fn new(limit: usize) -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Store the document as it was *before* a mutation.
    pub fn record(&mut self, before: Document) {
        self.past.push(before);
        if self.past.len() > self.limit {
            self.past.remove(0);
        }
        self.future.clear();
    }

    pub fn undo(&mut self, current: &mut Document) -> bool {
        let Some(previous) = self.past.pop() else {
            return false;
        };
        let replaced = std::mem::replace(current, previous);
        self.future.push(replaced);
        if self.future.len() > self.limit {
            self.future.remove(0);
        }
        true
    }

    pub fn redo(&mut self, current: &mut Document) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        let replaced = std::mem::replace(current, next);
        self.past.push(replaced);
        if self.past.len() > self.limit {
            self.past.remove(0);
        }
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }

    pub fn undo_len(&self) -> usize {
        self.past.len()
    }

    pub fn redo_len(&self) -> usize {
        self.future.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_restore_snapshots() {
        let mut history = History::new(10);
        let mut document = Document::new(100.0, 100.0, 72.0);

        let before = document.clone();
        document.add_rect(
            crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0),
            crate::Rgba8::WHITE,
        );
        history.record(before);

        assert!(history.can_undo());
        assert!(history.undo(&mut document));
        assert!(document.nodes.is_empty());
        assert!(history.can_redo());
        assert!(history.redo(&mut document));
        assert_eq!(document.nodes.len(), 1);
    }

    #[test]
    fn new_changes_clear_the_redo_stack() {
        let mut history = History::new(10);
        let mut document = Document::new(100.0, 100.0, 72.0);
        let before = document.clone();
        document.add_rect(
            crate::geometry::Rect::new(0.0, 0.0, 10.0, 10.0),
            crate::Rgba8::WHITE,
        );
        history.record(before);
        history.undo(&mut document);
        assert!(history.can_redo());

        let before = document.clone();
        document.add_ellipse(
            crate::geometry::Rect::new(0.0, 0.0, 20.0, 20.0),
            crate::Rgba8::BLACK,
        );
        history.record(before);
        assert!(!history.can_redo());
    }

    #[test]
    fn history_respects_its_limit() {
        let mut history = History::new(2);
        let document = Document::new(100.0, 100.0, 72.0);
        history.record(document.clone());
        history.record(document.clone());
        history.record(document.clone());
        assert_eq!(history.undo_len(), 2);
    }
}
