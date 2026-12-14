use crate::ast::{BlockNode, DocumentAst, NodeId, PresentationConfig};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DEFAULT_COALESCING_TIMEOUT: Duration = Duration::from_millis(1200);

/// Kind of in-block text edit used to group consecutive keystrokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEditKind {
    Insert,
    DeleteBackward,
    DeleteForward,
}

/// Grouping policy for an in-block edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditGroup {
    /// Never coalesced with adjacent edits (e.g. multi-character paste or structural change).
    Isolated,
    /// Coalesced with consecutive edits of the same kind in the same block within the timeout.
    Coalesce {
        kind: TextEditKind,
        /// When true, this edit still coalesces into the current group if eligible,
        /// then closes the group so the next edit starts a fresh Undo step.
        breaks_after: bool,
    },
}

/// Returns true if `c` closes the current typing coalescing group (whitespace or strong punctuation).
pub fn is_coalescing_boundary_char(c: char) -> bool {
    c.is_whitespace() || matches!(c, '.' | '!' | '?' | ';' | ':' | '…' | '«' | '»')
}

/// Returns true if `text` contains any coalescing boundary character.
pub fn is_coalescing_boundary_text(text: &str) -> bool {
    text.chars().any(is_coalescing_boundary_char)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DocumentMeta {
    schema_version: u32,
    next_node_id: u64,
    title: String,
    author: String,
    language: String,
    presenter_notes: BTreeMap<u64, String>,
    presentation: PresentationConfig,
}

impl DocumentMeta {
    fn from_doc(doc: &DocumentAst) -> Self {
        Self {
            schema_version: doc.schema_version,
            next_node_id: doc.next_node_id,
            title: doc.title.clone(),
            author: doc.author.clone(),
            language: doc.language.clone(),
            presenter_notes: doc.presenter_notes.clone(),
            presentation: doc.presentation,
        }
    }

    fn matches_doc(&self, doc: &DocumentAst) -> bool {
        self.schema_version == doc.schema_version
            && self.next_node_id == doc.next_node_id
            && self.title == doc.title
            && self.author == doc.author
            && self.language == doc.language
            && self.presenter_notes == doc.presenter_notes
            && self.presentation == doc.presentation
    }

    fn apply_to_doc(&self, doc: &mut DocumentAst) {
        doc.schema_version = self.schema_version;
        doc.next_node_id = self.next_node_id;
        doc.title = self.title.clone();
        doc.author = self.author.clone();
        doc.language = self.language.clone();
        doc.presenter_notes = self.presenter_notes.clone();
        doc.presentation = self.presentation;
    }
}

#[derive(Debug, Clone)]
struct HistorySnapshot {
    meta: Arc<DocumentMeta>,
    blocks: Vec<Arc<BlockNode>>,
}

impl HistorySnapshot {
    fn from_doc(doc: &DocumentAst) -> Self {
        Self {
            meta: Arc::new(DocumentMeta::from_doc(doc)),
            blocks: doc.blocks.iter().cloned().map(Arc::new).collect(),
        }
    }

    fn reconcile_from_doc(prev: &Self, next: &DocumentAst) -> (Self, bool) {
        let meta = if prev.meta.matches_doc(next) {
            Arc::clone(&prev.meta)
        } else {
            Arc::new(DocumentMeta::from_doc(next))
        };

        let mut by_id: Option<HashMap<NodeId, &Arc<BlockNode>>> = None;
        let mut blocks = Vec::with_capacity(next.blocks.len());
        for (idx, block) in next.blocks.iter().enumerate() {
            if let Some(prev_arc) = prev.blocks.get(idx)
                && prev_arc.id() == block.id()
                && **prev_arc == *block
            {
                blocks.push(Arc::clone(prev_arc));
                continue;
            }
            let lookup = by_id.get_or_insert_with(|| {
                prev.blocks
                    .iter()
                    .map(|arc| (arc.id(), arc))
                    .collect::<HashMap<_, _>>()
            });
            if let Some(prev_arc) = lookup.get(&block.id())
                && ***prev_arc == *block
            {
                blocks.push(Arc::clone(prev_arc));
            } else {
                blocks.push(Arc::new(block.clone()));
            }
        }

        let snapshot = Self { meta, blocks };
        let changed = !prev.same_content(&snapshot);
        (snapshot, changed)
    }

    fn same_content(&self, other: &Self) -> bool {
        (Arc::ptr_eq(&self.meta, &other.meta) || *self.meta == *other.meta)
            && self.blocks.len() == other.blocks.len()
            && self
                .blocks
                .iter()
                .zip(other.blocks.iter())
                .all(|(a, b)| Arc::ptr_eq(a, b) || **a == **b)
    }

    fn sync_to_doc(&self, doc: &mut DocumentAst, prev: &Self) {
        if !Arc::ptr_eq(&prev.meta, &self.meta) {
            self.meta.apply_to_doc(doc);
        }
        if doc.blocks.len() == self.blocks.len() && prev.blocks.len() == self.blocks.len() {
            for (idx, (old_arc, new_arc)) in prev.blocks.iter().zip(self.blocks.iter()).enumerate()
            {
                if !Arc::ptr_eq(old_arc, new_arc) {
                    doc.blocks[idx] = (**new_arc).clone();
                }
            }
        } else {
            doc.blocks = self.blocks.iter().map(|b| (**b).clone()).collect();
        }
    }

    fn block_arc(&self, id: NodeId) -> Option<Arc<BlockNode>> {
        self.blocks.iter().find(|b| b.id() == id).map(Arc::clone)
    }
}

#[derive(Debug, Clone, Copy)]
struct CoalescingState {
    block_id: NodeId,
    kind: TextEditKind,
    last_edit_at: Instant,
}

/// Snapshot-based Undo/Redo stack using per-block copy-on-write (`Arc<BlockNode>`)
/// and keystroke coalescing.
#[derive(Debug, Clone)]
pub struct DocumentHistory {
    past: VecDeque<HistorySnapshot>,
    present_snapshot: HistorySnapshot,
    present: DocumentAst,
    future: Vec<HistorySnapshot>,
    saved_snapshot: HistorySnapshot,
    max_depth: usize,
    coalescing: Option<CoalescingState>,
    coalescing_timeout: Duration,
}

impl DocumentHistory {
    pub fn new(initial: DocumentAst) -> Self {
        let present_snapshot = HistorySnapshot::from_doc(&initial);
        let saved_snapshot = present_snapshot.clone();
        Self {
            past: VecDeque::new(),
            present_snapshot,
            present: initial,
            future: Vec::new(),
            saved_snapshot,
            max_depth: 200,
            coalescing: None,
            coalescing_timeout: DEFAULT_COALESCING_TIMEOUT,
        }
    }

    pub fn current(&self) -> &DocumentAst {
        &self.present
    }

    pub fn current_arc(&self) -> Arc<DocumentAst> {
        Arc::new(self.present.clone())
    }

    /// Break the active keystroke coalescing group so the next edit creates a new Undo step.
    pub fn break_coalescing(&mut self) {
        self.coalescing = None;
    }

    /// Override the coalescing timeout window (defaults to 1200 ms).
    pub fn set_coalescing_timeout(&mut self, timeout: Duration) {
        self.coalescing_timeout = timeout;
    }

    fn push_past(&mut self, snapshot: HistorySnapshot) {
        self.past.push_back(snapshot);
        while self.past.len() > self.max_depth {
            self.past.pop_front();
        }
    }

    /// Apply a structural or multi-block mutation and reconcile shared block `Arc`s.
    /// Always breaks keystroke coalescing when the document changes.
    pub fn apply<F, R>(&mut self, mutate: F) -> R
    where
        F: FnOnce(&mut DocumentAst) -> R,
    {
        let mut next = self.present.clone();
        let result = mutate(&mut next);
        let (next_snapshot, changed) =
            HistorySnapshot::reconcile_from_doc(&self.present_snapshot, &next);
        if changed {
            self.coalescing = None;
            let prev = std::mem::replace(&mut self.present_snapshot, next_snapshot);
            self.push_past(prev);
            self.present = next;
            self.future.clear();
        }
        result
    }

    /// Apply a single-block mutation without cloning the rest of the document,
    /// optionally coalescing consecutive keystrokes into a single Undo step.
    pub fn apply_block_edit<F, R>(
        &mut self,
        block_id: NodeId,
        group: EditGroup,
        mutate: F,
    ) -> Option<R>
    where
        F: FnOnce(&mut BlockNode) -> R,
    {
        self.apply_block_edit_at(block_id, group, Instant::now(), mutate)
    }

    /// Deterministic timestamp variant of [`Self::apply_block_edit`].
    pub fn apply_block_edit_at<F, R>(
        &mut self,
        block_id: NodeId,
        group: EditGroup,
        now: Instant,
        mutate: F,
    ) -> Option<R>
    where
        F: FnOnce(&mut BlockNode) -> R,
    {
        let idx = self.present.index_of(block_id)?;
        let mut candidate = self.present.blocks[idx].clone();
        let result = mutate(&mut candidate);
        if candidate == self.present.blocks[idx] {
            return Some(result);
        }

        let can_coalesce = match (group, self.coalescing) {
            (EditGroup::Coalesce { kind, .. }, Some(state)) => {
                state.block_id == block_id
                    && state.kind == kind
                    && now.saturating_duration_since(state.last_edit_at) <= self.coalescing_timeout
            }
            _ => false,
        };

        if !can_coalesce {
            self.push_past(self.present_snapshot.clone());
        }

        self.present.blocks[idx] = candidate.clone();
        self.present_snapshot.blocks[idx] = Arc::new(candidate);
        self.future.clear();

        self.coalescing = match group {
            EditGroup::Coalesce {
                kind,
                breaks_after: false,
            } => Some(CoalescingState {
                block_id,
                kind,
                last_edit_at: now,
            }),
            EditGroup::Isolated | EditGroup::Coalesce { .. } => None,
        };

        Some(result)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo_depth(&self) -> usize {
        self.past.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.future.len()
    }

    pub fn is_dirty(&self) -> bool {
        !self.present_snapshot.same_content(&self.saved_snapshot)
    }

    pub fn mark_saved(&mut self) {
        self.saved_snapshot = self.present_snapshot.clone();
        self.coalescing = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.past.pop_back() else {
            return false;
        };
        self.coalescing = None;
        prev.sync_to_doc(&mut self.present, &self.present_snapshot);
        let old = std::mem::replace(&mut self.present_snapshot, prev);
        self.future.push(old);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        self.coalescing = None;
        next.sync_to_doc(&mut self.present, &self.present_snapshot);
        let old = std::mem::replace(&mut self.present_snapshot, next);
        self.push_past(old);
        true
    }

    /// Returns the shared `Arc<BlockNode>` currently held for `id`, if present.
    pub fn block_arc(&self, id: NodeId) -> Option<Arc<BlockNode>> {
        self.present_snapshot.block_arc(id)
    }

    /// Returns the shared `Arc<BlockNode>` in the last saved snapshot for `id`, if present.
    pub fn saved_block_arc(&self, id: NodeId) -> Option<Arc<BlockNode>> {
        self.saved_snapshot.block_arc(id)
    }

    /// Returns the shared `Arc<BlockNode>` `steps_back` entries into the undo stack (`0` = most recent).
    pub fn past_block_arc(&self, steps_back: usize, id: NodeId) -> Option<Arc<BlockNode>> {
        let idx = self.past.len().checked_sub(1 + steps_back)?;
        self.past.get(idx)?.block_arc(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BlockNode, InlineNode, Visibility};

    fn append_char(block: &mut BlockNode, c: char) {
        if let BlockNode::Paragraph { children, .. } | BlockNode::Heading { children, .. } = block {
            if let Some(InlineNode::Text { text }) = children.last_mut() {
                text.push(c);
            } else {
                children.push(InlineNode::Text {
                    text: c.to_string(),
                });
            }
        }
    }

    fn block_text(doc: &DocumentAst, id: NodeId) -> String {
        let idx = doc.index_of(id).expect("block must exist");
        let children = match &doc.blocks[idx] {
            BlockNode::Paragraph { children, .. } | BlockNode::Heading { children, .. } => children,
            _ => return String::new(),
        };
        children
            .iter()
            .filter_map(|n| match n {
                InlineNode::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn contract_undo_redo_across_branch_move_and_text_edit() {
        let mut doc = DocumentAst::new("History Contract", "en");
        let h_a = doc.push_heading(1, "Alpha", Some("Note A".into()));
        doc.push_paragraph("Alpha details", Visibility::All);
        let h_b = doc.push_heading(1, "Beta", Some("Note B".into()));
        doc.push_paragraph("Beta details", Visibility::All);

        let mut history = DocumentHistory::new(doc);
        assert!(!history.can_undo());

        // Move Beta branch before Alpha
        let moved = history.apply(|d| d.move_branch(h_b, 0));
        assert!(moved);
        assert!(history.can_undo());
        assert_eq!(history.current().mindmap_outline()[0].id, h_b);

        // Edit Alpha heading text
        history.apply(|d| {
            if let Some(BlockNode::Heading { children, .. }) = d.block_mut(h_a) {
                *children = vec![InlineNode::Text {
                    text: "Alpha Updated".into(),
                }];
            }
        });

        // Undo text edit -> Alpha restored, Beta still first
        assert!(history.undo());
        assert_eq!(history.current().mindmap_outline()[0].id, h_b);
        assert_eq!(history.current().mindmap_outline()[1].title, "Alpha");

        // Undo branch move -> original order restored
        assert!(history.undo());
        assert_eq!(history.current().mindmap_outline()[0].id, h_a);
        assert_eq!(history.current().mindmap_outline()[1].id, h_b);
        assert!(!history.can_undo());

        // Redo both
        assert!(history.redo());
        assert_eq!(history.current().mindmap_outline()[0].id, h_b);
        assert!(history.redo());
        assert_eq!(
            history.current().mindmap_outline()[1].title,
            "Alpha Updated"
        );
    }

    #[test]
    fn contract_typing_coalesces_and_breaks_on_boundary_block_or_timeout() {
        let mut doc = DocumentAst::new("Coalescing Contract", "fr");
        let p1 = doc.push_paragraph("", Visibility::All);
        let p2 = doc.push_paragraph("", Visibility::All);
        let mut history = DocumentHistory::new(doc);
        let t0 = Instant::now();

        // 1. Typing "Bonjour " coalesces into 1 Undo step, and space closes the group.
        for (i, c) in "Bonjour ".chars().enumerate() {
            let t = t0 + Duration::from_millis((i as u64) * 50);
            history.apply_block_edit_at(
                p1,
                EditGroup::Coalesce {
                    kind: TextEditKind::Insert,
                    breaks_after: is_coalescing_boundary_char(c),
                },
                t,
                |b| append_char(b, c),
            );
        }
        assert_eq!(block_text(history.current(), p1), "Bonjour ");
        assert_eq!(history.undo_depth(), 1);

        // 2. Typing "monde!" coalesces into a second Undo step, and '!' closes the group.
        for (i, c) in "monde!".chars().enumerate() {
            let t = t0 + Duration::from_millis(450 + (i as u64) * 50);
            history.apply_block_edit_at(
                p1,
                EditGroup::Coalesce {
                    kind: TextEditKind::Insert,
                    breaks_after: is_coalescing_boundary_char(c),
                },
                t,
                |b| append_char(b, c),
            );
        }
        assert_eq!(block_text(history.current(), p1), "Bonjour monde!");
        assert_eq!(history.undo_depth(), 2);

        // 3. Changing block breaks coalescing even within the timeout.
        history.apply_block_edit_at(
            p2,
            EditGroup::Coalesce {
                kind: TextEditKind::Insert,
                breaks_after: false,
            },
            t0 + Duration::from_millis(800),
            |b| append_char(b, 'X'),
        );
        assert_eq!(history.undo_depth(), 3);

        // 4. Explicit break_coalescing starts a new Undo step on the same block.
        history.break_coalescing();
        history.apply_block_edit_at(
            p2,
            EditGroup::Coalesce {
                kind: TextEditKind::Insert,
                breaks_after: false,
            },
            t0 + Duration::from_millis(850),
            |b| append_char(b, 'Y'),
        );
        assert_eq!(history.undo_depth(), 4);

        // 5. Exceeding the timeout breaks coalescing deterministically.
        history.apply_block_edit_at(
            p2,
            EditGroup::Coalesce {
                kind: TextEditKind::Insert,
                breaks_after: false,
            },
            t0 + Duration::from_millis(2500),
            |b| append_char(b, 'Z'),
        );
        assert_eq!(block_text(history.current(), p2), "XYZ");
        assert_eq!(history.undo_depth(), 5);

        // Undo step by step verifies each coalesced group.
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p2), "XY");
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p2), "X");
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p2), "");
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p1), "Bonjour ");
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p1), "");
        assert!(!history.can_undo());
    }

    #[test]
    fn contract_structural_sharing_preserves_arc_pointers_for_unchanged_blocks() {
        let mut doc = DocumentAst::new("Arc Sharing", "en");
        let h1 = doc.push_heading(1, "Chapter 1", None);
        let p1 = doc.push_paragraph("Unchanged paragraph", Visibility::All);
        let h2 = doc.push_heading(1, "Chapter 2", None);
        let p2 = doc.push_paragraph("Edited paragraph", Visibility::All);

        let mut history = DocumentHistory::new(doc);
        let saved_h1 = history.saved_block_arc(h1).unwrap();
        let saved_p1 = history.saved_block_arc(p1).unwrap();
        let saved_p2 = history.saved_block_arc(p2).unwrap();

        // Single-block edit only replaces the modified block Arc.
        history.apply_block_edit(
            p2,
            EditGroup::Coalesce {
                kind: TextEditKind::Insert,
                breaks_after: false,
            },
            |b| append_char(b, '!'),
        );

        assert!(Arc::ptr_eq(&saved_h1, &history.block_arc(h1).unwrap()));
        assert!(Arc::ptr_eq(&saved_p1, &history.block_arc(p1).unwrap()));
        assert!(!Arc::ptr_eq(&saved_p2, &history.block_arc(p2).unwrap()));
        assert!(Arc::ptr_eq(
            &saved_p2,
            &history.past_block_arc(0, p2).unwrap()
        ));

        // Structural branch move reuses Arcs for every moved/unchanged block.
        let before_move_p2 = history.block_arc(p2).unwrap();
        assert!(history.apply(|d| d.move_branch(h2, 0)));
        assert!(Arc::ptr_eq(&saved_h1, &history.block_arc(h1).unwrap()));
        assert!(Arc::ptr_eq(&saved_p1, &history.block_arc(p1).unwrap()));
        assert!(Arc::ptr_eq(
            &before_move_p2,
            &history.block_arc(p2).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &saved_h1,
            &history.past_block_arc(0, h1).unwrap()
        ));
    }

    #[test]
    fn contract_is_dirty_integrity_across_undo_redo_save_and_coalescing() {
        let mut doc = DocumentAst::new("Dirty Integrity", "fr");
        let p = doc.push_paragraph("Init", Visibility::All);
        let mut history = DocumentHistory::new(doc);
        let t0 = Instant::now();

        assert!(!history.is_dirty());

        // Typing coalesced characters dirties the document.
        for (i, c) in "abc".chars().enumerate() {
            history.apply_block_edit_at(
                p,
                EditGroup::Coalesce {
                    kind: TextEditKind::Insert,
                    breaks_after: false,
                },
                t0 + Duration::from_millis((i as u64) * 40),
                |b| append_char(b, c),
            );
        }
        assert!(history.is_dirty());

        // Undo back to initial state clears dirty flag.
        assert!(history.undo());
        assert!(!history.is_dirty());

        // Redo restores dirty state.
        assert!(history.redo());
        assert!(history.is_dirty());

        // Saving marks current state clean and breaks coalescing.
        history.mark_saved();
        assert!(!history.is_dirty());

        // Typing immediately after save must NOT coalesce into the saved snapshot.
        history.apply_block_edit_at(
            p,
            EditGroup::Coalesce {
                kind: TextEditKind::Insert,
                breaks_after: false,
            },
            t0 + Duration::from_millis(200),
            |b| append_char(b, 'd'),
        );
        assert!(history.is_dirty());
        assert_eq!(block_text(history.current(), p), "Initabcd");

        // Undo returns to saved point -> clean again.
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p), "Initabc");
        assert!(!history.is_dirty());

        // Undo past saved point -> dirty again.
        assert!(history.undo());
        assert_eq!(block_text(history.current(), p), "Init");
        assert!(history.is_dirty());

        // Redo back to saved point -> clean again.
        assert!(history.redo());
        assert!(!history.is_dirty());
    }
}
