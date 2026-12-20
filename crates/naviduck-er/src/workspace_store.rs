//! Shared GPUI entity holding the live [`WorkspaceDoc`] and coordinating cross-pane events
//! between the workspace overview, model editor, and diagram editor.

use std::path::PathBuf;

use gpui_kit::{Context, EventEmitter};
use uuid::Uuid;

use crate::document::WorkspaceDoc;
use crate::document::model::ModelObjectRef;

#[derive(Clone, Debug)]
pub enum WorkspaceStoreEvent {
    Changed,
    PresentationChanged,
    OpenModelObject {
        model_id: Uuid,
        target: ModelObjectRef,
    },
    LocateInDiagram {
        model_id: Uuid,
        object_id: Uuid,
    },
}

pub struct WorkspaceStore {
    pub doc: WorkspaceDoc,
    pub path: Option<PathBuf>,
    pub is_external: bool,
    pub dirty: bool,
    pub revision: u64,
}

impl EventEmitter<WorkspaceStoreEvent> for WorkspaceStore {}

impl WorkspaceStore {
    pub fn new(doc: WorkspaceDoc, path: Option<PathBuf>, is_external: bool) -> Self {
        Self {
            doc,
            path,
            is_external,
            dirty: false,
            revision: 0,
        }
    }

    pub fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut WorkspaceDoc) -> bool) {
        if f(&mut self.doc) {
            self.dirty = true;
            self.revision = self.revision.wrapping_add(1);
            cx.emit(WorkspaceStoreEvent::Changed);
            cx.notify();
        }
    }

    pub fn mark_saved(&mut self, path: PathBuf, is_external: bool, cx: &mut Context<Self>) {
        self.path = Some(path);
        self.is_external = is_external;
        self.dirty = false;
        cx.emit(WorkspaceStoreEvent::Changed);
        cx.notify();
    }

    pub fn open_object_in_model(
        &mut self,
        model_id: Uuid,
        target: ModelObjectRef,
        cx: &mut Context<Self>,
    ) {
        cx.emit(WorkspaceStoreEvent::OpenModelObject { model_id, target });
    }

    pub fn locate_in_diagram(&mut self, model_id: Uuid, object_id: Uuid, cx: &mut Context<Self>) {
        cx.emit(WorkspaceStoreEvent::LocateInDiagram {
            model_id,
            object_id,
        });
    }

    pub fn notify_presentation_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceStoreEvent::PresentationChanged);
        cx.notify();
    }
}
