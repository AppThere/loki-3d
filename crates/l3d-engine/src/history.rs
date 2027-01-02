//! The undo journal: the document as it stood before each change, so that undo and redo can put it back.
//!
//! A step keeps a whole copy of the document's state. That is cheap, because meshes are shared (`Arc`) and only the
//! objects that a change touches are new; it is also simple and can't drift from the commands, because no command
//! has to say how to reverse itself.

use std::collections::HashMap;
use std::sync::Arc;

use l3d_core::{Id, Scene};
use l3d_io::Source;
use l3d_mesh::{EditMesh, TriMesh};

/// How many changes undo can go back. The oldest steps are dropped past it.
pub(crate) const MAX_STEPS: usize = 256;

/// Everything that undo puts back: the scene, the geometry, where each object came from and what was selected.
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub scene: Scene,
    pub meshes: HashMap<Id, Arc<TriMesh>>,
    pub polygons: HashMap<Id, Arc<EditMesh>>,
    pub modifiers: HashMap<Id, Arc<Vec<l3d_modifiers::Modifier>>>,
    pub sources: HashMap<Id, Source>,
    pub selection: Vec<Id>,
}

/// One change: its label, as the Edit menu shows it, and the document from the other side of it.
#[derive(Debug)]
struct Step {
    label: &'static str,
    state: Snapshot,
}

/// The changes that can be undone and the undone changes that can be redone.
#[derive(Debug, Default)]
pub(crate) struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl History {
    /// Records a change made under `label`, with the document as it was before. A new change ends what could be redone.
    pub fn record(&mut self, label: &'static str, before: Snapshot) {
        self.redo.clear();
        self.undo.push(Step { label, state: before });
        if self.undo.len() > MAX_STEPS {
            let extra = self.undo.len() - MAX_STEPS;
            self.undo.drain(..extra);
        }
    }

    /// Takes the last change back: answers its label and the document before it, and keeps `now` for redo.
    pub fn undo(&mut self, now: Snapshot) -> Option<(&'static str, Snapshot)> {
        let step = self.undo.pop()?;
        self.redo.push(Step { label: step.label, state: now });
        Some((step.label, step.state))
    }

    /// Makes the last undone change again: answers its label and the document after it, and keeps `now` for undo.
    pub fn redo(&mut self, now: Snapshot) -> Option<(&'static str, Snapshot)> {
        let step = self.redo.pop()?;
        self.undo.push(Step { label: step.label, state: now });
        Some((step.label, step.state))
    }

    /// The labels of the changes undo would take back, oldest first.
    pub fn undo_labels(&self) -> Vec<&'static str> {
        self.undo.iter().map(|s| s.label).collect()
    }

    /// The labels of the changes redo would make again, the next one last.
    pub fn redo_labels(&self) -> Vec<&'static str> {
        self.redo.iter().map(|s| s.label).collect()
    }

    /// Forgets every step, when another document takes this one's place.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}
