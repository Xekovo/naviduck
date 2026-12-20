//! Model workspace panel (`ModelWorkspaceDesignViewController`, `F-MDL-002`..`004`, 70-models-er.md §4).
//! Holds the workspace Overview (Detail & Icon views, category filters, search, property pane)
//! plus inner tabs for `ModelEditorView`, `DiagramEditorView`, and Data Dictionary stub.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelEvent, PanelId, PanelInfo, TabGroup, panel_handle, register_panel,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window, div,
};
use naviduck_ui::assets::lucide;
use naviduck_ui::skin::{FormRow, truncated};
use naviduck_ui::{palette, tabs, tokens};
use rust_i18n::t;
use uuid::Uuid;

use crate::actions::{
    DeleteWorkspaceItem, NewDiagramItem, NewDictionaryItem, NewModelItem, RenameWorkspaceItem,
    SaveWorkspace, SaveWorkspaceAs, SaveWorkspaceAsExternal, ToggleProperties,
    notify_model_list_changed,
};
use crate::diagram_editor::DiagramEditorView;
use crate::dialogs::{NewModelDialog, ask_name};
use crate::dictionary::DictionaryEditorView;
use crate::document::diagram::DiagramDoc;
use crate::document::search::{SearchFilter, SearchMatchMode};
use crate::document::store::{
    format_modified_ms, internal_workspace_path, list_internal_workspaces, load_workspace,
    save_workspace,
};
use crate::document::{DataDictionaryDoc, WorkspaceDoc};
use crate::model_editor::ModelEditorView;
use crate::workspace_store::{WorkspaceStore, WorkspaceStoreEvent};

pub const MODEL_WORKSPACE_PANEL: &str = "ModelWorkspacePanel";
type AfterSaveCb = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct OpenWorkspaces {
    panels: Vec<WeakEntity<ModelWorkspacePanel>>,
    active: Option<WeakEntity<ModelWorkspacePanel>>,
}

impl gpui_kit::Global for OpenWorkspaces {}

pub(crate) fn register_open_workspace(panel: &Entity<ModelWorkspacePanel>, cx: &mut App) {
    if !cx.has_global::<OpenWorkspaces>() {
        cx.set_global(OpenWorkspaces::default());
    }
    let reg = cx.global_mut::<OpenWorkspaces>();
    reg.panels.retain(|w| w.upgrade().is_some());
    let weak = panel.downgrade();
    if !reg.panels.iter().any(|w| w.entity_id() == weak.entity_id()) {
        reg.panels.push(weak);
    }
}

pub(crate) fn set_active_workspace(panel: Option<&Entity<ModelWorkspacePanel>>, cx: &mut App) {
    if !cx.has_global::<OpenWorkspaces>() {
        cx.set_global(OpenWorkspaces::default());
    }
    let reg = cx.global_mut::<OpenWorkspaces>();
    reg.panels.retain(|w| w.upgrade().is_some());
    reg.active = panel.map(Entity::downgrade);
}

pub fn open_workspace_panels(cx: &App) -> Vec<Entity<ModelWorkspacePanel>> {
    cx.try_global::<OpenWorkspaces>()
        .map(|reg| reg.panels.iter().filter_map(WeakEntity::upgrade).collect())
        .unwrap_or_default()
}

pub fn active_workspace_panel(cx: &App) -> Option<Entity<ModelWorkspacePanel>> {
    cx.try_global::<OpenWorkspaces>()
        .and_then(|reg| reg.active.as_ref().and_then(WeakEntity::upgrade))
        .or_else(|| open_workspace_panels(cx).into_iter().next())
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = er_ws, no_json)]
struct WsSetSearchMode {
    mode: String,
}

gpui_kit::actions!(er_ws, [WsToggleSearchCase, WsOpenSelected]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceCategory {
    All,
    Model,
    Diagram,
    Dictionary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OverviewViewMode {
    Detail,
    Icon,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Name,
    Kind,
    Modified,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkspaceItemRef {
    Model(Uuid),
    Diagram(Uuid),
    Dictionary(Uuid),
}

enum OpenInnerTab {
    Model(Uuid, Entity<ModelEditorView>),
    Diagram(Uuid, Entity<DiagramEditorView>),
    Dictionary(Uuid, Entity<DictionaryEditorView>),
}

impl OpenInnerTab {
    fn item_ref(&self) -> WorkspaceItemRef {
        match self {
            Self::Model(id, _) => WorkspaceItemRef::Model(*id),
            Self::Diagram(id, _) => WorkspaceItemRef::Diagram(*id),
            Self::Dictionary(id, _) => WorkspaceItemRef::Dictionary(*id),
        }
    }
}

struct OverviewRow {
    item: WorkspaceItemRef,
    name: String,
    kind_label: String,
    icon: &'static str,
    icon_color: fn(&tokens::Palette) -> gpui_kit::Hsla,
    modified: String,
}

pub(crate) fn init(cx: &mut App) {
    register_panel(cx, MODEL_WORKSPACE_PANEL, |_, window, cx| {
        panel_handle(ModelWorkspacePanel::new_untitled(window, cx))
    });
}

pub struct ModelWorkspacePanel {
    pub store: Entity<WorkspaceStore>,
    focus_handle: FocusHandle,
    category: WorkspaceCategory,
    view_mode: OverviewViewMode,
    sort_col: SortCol,
    sort_asc: bool,
    search: SearchFilter,
    search_input: Entity<InputState>,
    selected: Option<WorkspaceItemRef>,
    inner_tabs: Vec<OpenInnerTab>,
    active_tab: usize,
    show_properties: bool,
    active_in_dock: bool,
    closing_confirmed: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for ModelWorkspacePanel {}

impl Focusable for ModelWorkspacePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ModelWorkspacePanel {
    fn panel_name(&self) -> &'static str {
        MODEL_WORKSPACE_PANEL
    }

    fn closable(&self, cx: &App) -> bool {
        !self.store.read(cx).dirty || self.closing_confirmed
    }

    fn dump(&self, _: &App) -> gpui_kit::component::dock::PanelState {
        gpui_kit::component::dock::PanelState {
            panel_name: MODEL_WORKSPACE_PANEL.into(),
            children: Vec::new(),
            info: PanelInfo::panel(serde_json::Value::Null),
        }
    }

    fn on_added_to(
        &mut self,
        group: WeakEntity<TabGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PanelId::from(cx.entity_id());
        tabs::added(id, group, cx);
        let home = window.window_handle();
        let weak = cx.entity().downgrade();
        tabs::set_close_guard(
            id,
            Rc::new(move |cx| {
                let weak = weak.clone();
                let _ = home.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.ask_close(window, cx));
                });
            }),
            cx,
        );
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.active_in_dock = active;
        let id = PanelId::from(cx.entity_id());
        tabs::set_active(id, active, cx);
        if active {
            set_active_workspace(Some(&cx.entity()), cx);
            self.sync_menu_surface(cx);
        } else {
            if active_workspace_panel(cx).is_some_and(|p| p.entity_id() == cx.entity_id()) {
                set_active_workspace(None, cx);
            }
            tabs::set_model_surface(id, false, tabs::ModelMenu::default(), cx);
        }
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let id = PanelId::from(cx.entity_id());
        tabs::set_model_surface(id, false, tabs::ModelMenu::default(), cx);
        let _moving = tabs::removed(id, cx);
    }
}

impl Panel for ModelWorkspacePanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let p = palette(cx);
        tabs::title(
            PanelId::from(cx.entity_id()),
            Some(lucide("workflow").text_color(p.icon_blue)),
            store.doc.name.clone(),
            None,
            store.dirty,
        )
    }
}

impl ModelWorkspacePanel {
    pub fn new_untitled(window: &mut Window, cx: &mut App) -> Entity<Self> {
        let doc = WorkspaceDoc::new(t!("er.list.untitled_workspace").to_string());
        let store = cx.new(|_| WorkspaceStore::new(doc, None, false));
        Self::with_store(store, window, cx)
    }

    pub fn open_file(
        path: PathBuf,
        is_external: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let doc = load_workspace(&path)?;
        let store = cx.new(|_| WorkspaceStore::new(doc, Some(path), is_external));
        Ok(Self::with_store(store, window, cx))
    }

    pub fn restore_from_autosave(
        mut doc: WorkspaceDoc,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let meta = doc.autosave.take();
        let (path, is_external) = meta
            .as_ref()
            .map(|m| (m.source_path.clone(), m.is_external))
            .unwrap_or((None, false));
        let store = cx.new(|_| {
            let mut st = WorkspaceStore::new(doc, path, is_external);
            st.dirty = true;
            st
        });
        let panel = Self::with_store(store, window, cx);
        if let Some(meta) = meta {
            panel.update(cx, |this, cx| {
                for tab in meta.open_tabs {
                    this.open_item(crate::recovery::from_tab_ref(tab), window, cx);
                }
                if meta.active_tab <= this.inner_tabs.len() {
                    this.active_tab = meta.active_tab;
                }
                this.selected = meta.selected.map(crate::recovery::from_tab_ref);
                this.sync_menu_surface(cx);
                cx.notify();
            });
        }
        panel
    }

    pub(crate) fn autosave_view_state(
        &self,
    ) -> (Vec<WorkspaceItemRef>, usize, Option<WorkspaceItemRef>) {
        let tabs = self.inner_tabs.iter().map(OpenInnerTab::item_ref).collect();
        (tabs, self.active_tab, self.selected)
    }

    pub fn with_store(
        store: Entity<WorkspaceStore>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let panel = cx.new(|cx| {
            let search_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(t!("er.workspace.search_placeholder").to_string())
            });
            let mut subs = Vec::new();
            subs.push(cx.subscribe_in(
                &search_input,
                window,
                |this: &mut Self, state, ev, _, cx| {
                    if let InputEvent::Change = ev {
                        this.search.query = state.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ));
            subs.push(cx.subscribe_in(
                &store,
                window,
                |this: &mut Self, _, ev: &WorkspaceStoreEvent, window, cx| match ev {
                    WorkspaceStoreEvent::Changed => {
                        this.prune_closed_or_deleted_tabs(cx);
                        this.sync_menu_surface(cx);
                        cx.notify();
                    }
                    WorkspaceStoreEvent::PresentationChanged => {
                        this.sync_menu_surface(cx);
                        cx.notify();
                    }
                    WorkspaceStoreEvent::OpenModelObject { model_id, target } => {
                        this.open_model_object(*model_id, *target, window, cx);
                    }
                    WorkspaceStoreEvent::LocateInDiagram {
                        model_id: _,
                        object_id,
                    } => {
                        this.locate_object_in_diagram(*object_id, window, cx);
                    }
                },
            ));

            Self {
                store,
                focus_handle: cx.focus_handle().tab_stop(true),
                category: WorkspaceCategory::All,
                view_mode: OverviewViewMode::Detail,
                sort_col: SortCol::Name,
                sort_asc: true,
                search: SearchFilter::default(),
                search_input,
                selected: None,
                inner_tabs: Vec::new(),
                active_tab: 0,
                show_properties: true,
                active_in_dock: false,
                closing_confirmed: false,
                _subs: subs,
            }
        });
        register_open_workspace(&panel, cx);
        panel
    }

    pub fn store(&self) -> &Entity<WorkspaceStore> {
        &self.store
    }

    pub fn set_category(&mut self, category: WorkspaceCategory, cx: &mut Context<Self>) {
        self.category = category;
        cx.notify();
    }

    pub fn set_view_mode(&mut self, mode: OverviewViewMode, cx: &mut Context<Self>) {
        self.view_mode = mode;
        cx.notify();
    }

    pub fn active_diagram_editor(&self) -> Option<Entity<DiagramEditorView>> {
        self.active_tab
            .checked_sub(1)
            .and_then(|ix| self.inner_tabs.get(ix))
            .and_then(|t| match t {
                OpenInnerTab::Diagram(_, view) => Some(view.clone()),
                _ => None,
            })
    }

    pub fn active_model_editor(&self) -> Option<Entity<ModelEditorView>> {
        self.active_tab
            .checked_sub(1)
            .and_then(|ix| self.inner_tabs.get(ix))
            .and_then(|t| match t {
                OpenInnerTab::Model(_, view) => Some(view.clone()),
                _ => None,
            })
    }

    pub fn active_dictionary_editor(&self) -> Option<Entity<DictionaryEditorView>> {
        self.active_tab
            .checked_sub(1)
            .and_then(|ix| self.inner_tabs.get(ix))
            .and_then(|t| match t {
                OpenInnerTab::Dictionary(_, view) => Some(view.clone()),
                _ => None,
            })
    }

    pub fn is_presentation_mode(&self, cx: &App) -> bool {
        self.active_diagram_editor()
            .is_some_and(|d| d.read(cx).presentation_mode)
    }

    fn sync_menu_surface(&self, cx: &mut Context<Self>) {
        if !self.active_in_dock {
            return;
        }
        let panel_id = PanelId::from(cx.entity_id());
        let doc = &self.store.read(cx).doc;
        let model_menu = if let Some(diag_ent) = self.active_diagram_editor() {
            let did = diag_ent.read(cx).diagram_id;
            let show_props = diag_ent.read(cx).show_properties;
            let presentation = diag_ent.read(cx).presentation_mode;
            let d = doc.diagram(did);
            tabs::ModelMenu {
                active_diagram: true,
                presentation,
                show_grid: d.is_some_and(|x| x.show_grid),
                show_page_borders: d.is_some_and(|x| x.show_page_borders),
                snap_to_grid: d.is_some_and(|x| x.snap_to_grid),
                show_properties: show_props,
            }
        } else {
            let show_props = if let Some(model_ent) = self.active_model_editor() {
                model_ent.read(cx).show_properties
            } else {
                self.show_properties
            };
            tabs::ModelMenu {
                active_diagram: false,
                presentation: false,
                show_grid: false,
                show_page_borders: false,
                snap_to_grid: false,
                show_properties: show_props,
            }
        };
        tabs::set_model_surface(panel_id, true, model_menu, cx);
    }

    fn prune_closed_or_deleted_tabs(&mut self, cx: &App) {
        let doc = &self.store.read(cx).doc;
        self.inner_tabs.retain(|t| match t {
            OpenInnerTab::Model(id, _) => doc.model(*id).is_some(),
            OpenInnerTab::Diagram(id, _) => doc.diagram(*id).is_some(),
            OpenInnerTab::Dictionary(id, _) => doc.dictionary(*id).is_some(),
        });
        if self.active_tab > self.inner_tabs.len() {
            self.active_tab = self.inner_tabs.len();
        }
    }

    pub fn open_item(
        &mut self,
        item: WorkspaceItemRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.inner_tabs.iter().position(|t| t.item_ref() == item) {
            self.active_tab = ix + 1;
            self.sync_menu_surface(cx);
            cx.notify();
            return;
        }
        let store = self.store.clone();
        let show_props = self.show_properties;
        let new_tab = match item {
            WorkspaceItemRef::Model(id) => {
                if self.store.read(cx).doc.model(id).is_none() {
                    return;
                }
                let editor = cx.new(|cx| ModelEditorView::new(store, id, show_props, window, cx));
                OpenInnerTab::Model(id, editor)
            }
            WorkspaceItemRef::Diagram(id) => {
                if self.store.read(cx).doc.diagram(id).is_none() {
                    return;
                }
                let editor = cx.new(|cx| DiagramEditorView::new(store, id, show_props, window, cx));
                OpenInnerTab::Diagram(id, editor)
            }
            WorkspaceItemRef::Dictionary(id) => {
                if self.store.read(cx).doc.dictionary(id).is_none() {
                    return;
                }
                let editor = cx.new(|cx| DictionaryEditorView::new(store, id, window, cx));
                OpenInnerTab::Dictionary(id, editor)
            }
        };
        self.inner_tabs.push(new_tab);
        self.active_tab = self.inner_tabs.len();
        self.sync_menu_surface(cx);
        cx.notify();
    }

    pub fn close_inner_tab(&mut self, index_one_based: usize, cx: &mut Context<Self>) {
        if index_one_based == 0 || index_one_based > self.inner_tabs.len() {
            return;
        }
        self.inner_tabs.remove(index_one_based - 1);
        if self.active_tab == index_one_based {
            self.active_tab = index_one_based.saturating_sub(1);
        } else if self.active_tab > index_one_based {
            self.active_tab -= 1;
        }
        self.sync_menu_surface(cx);
        cx.notify();
    }

    fn open_model_object(
        &mut self,
        model_id: Uuid,
        target: crate::document::model::ModelObjectRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_item(WorkspaceItemRef::Model(model_id), window, cx);
        if let Some(editor) = self.active_model_editor() {
            editor.update(cx, |m, cx| m.open_object(target, window, cx));
        }
    }

    fn locate_object_in_diagram(
        &mut self,
        object_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diag_id = {
            let doc = &self.store.read(cx).doc;
            doc.diagrams
                .iter()
                .find(|d| {
                    d.items
                        .iter()
                        .any(|i| i.referenced_object_id() == Some(object_id))
                })
                .map(|d| d.id)
        };
        if let Some(did) = diag_id {
            self.open_item(WorkspaceItemRef::Diagram(did), window, cx);
            if let Some(editor) = self.active_diagram_editor() {
                editor.update(cx, |v, cx| v.locate_object(object_id, cx));
            }
        }
    }

    pub fn new_model_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing_names: Vec<String> = self
            .store
            .read(cx)
            .doc
            .models
            .iter()
            .map(|m| m.name.clone())
            .collect();
        let default_name = self
            .store
            .read(cx)
            .doc
            .next_model_name(t!("er.new_model.default_model_name").as_ref());
        let weak = cx.entity().downgrade();
        NewModelDialog::open(
            default_name,
            move |name| {
                !name.trim().is_empty()
                    && !existing_names
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(name.trim()))
            },
            move |model, window, cx| {
                let model_id = model.id;
                let _ = weak.update(cx, |this, cx| {
                    this.store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| {
                            doc.models.push(model);
                            true
                        });
                    });
                    this.open_item(WorkspaceItemRef::Model(model_id), window, cx);
                });
            },
            window,
            cx,
        );
    }

    pub fn new_diagram_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc_snapshot = self.store.read(cx).doc.clone();
        let default_name =
            doc_snapshot.next_diagram_name(t!("er.new_model.default_diagram_name").as_ref());
        let existing = doc_snapshot;
        let weak = cx.entity().downgrade();
        ask_name(
            t!("er.new_model.new_diagram_title").to_string(),
            t!("er.new_model.diagram_name").to_string(),
            default_name,
            move |name| {
                if name.trim().is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if !existing.diagram_name_available(name, None) {
                    return Err(t!("er.workspace.name_duplicate").to_string());
                }
                Ok(())
            },
            move |name, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let mut created_id = None;
                    this.store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| {
                            let default_model = doc.models.first().map(|m| m.id);
                            let diag = DiagramDoc::new(name, default_model);
                            created_id = Some(diag.id);
                            doc.diagrams.push(diag);
                            true
                        });
                    });
                    if let Some(id) = created_id {
                        this.open_item(WorkspaceItemRef::Diagram(id), window, cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn new_dictionary_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc_snapshot = self.store.read(cx).doc.clone();
        let default_name =
            doc_snapshot.next_dictionary_name(t!("er.new_model.default_dictionary_name").as_ref());
        let existing = doc_snapshot;
        let weak = cx.entity().downgrade();
        ask_name(
            t!("er.new_model.new_dictionary_title").to_string(),
            t!("er.new_model.dictionary_name").to_string(),
            default_name,
            move |name| {
                if name.trim().is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if !existing.dictionary_name_available(name, None) {
                    return Err(t!("er.workspace.name_duplicate").to_string());
                }
                Ok(())
            },
            move |name, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let mut created_id = None;
                    this.store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| {
                            let dict = DataDictionaryDoc::new(name);
                            created_id = Some(dict.id);
                            doc.dictionaries.push(dict);
                            true
                        });
                    });
                    if let Some(id) = created_id {
                        this.open_item(WorkspaceItemRef::Dictionary(id), window, cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    fn rename_item(
        &mut self,
        target: WorkspaceItemRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.store.read(cx).doc.clone();
        let current_name = match target {
            WorkspaceItemRef::Model(id) => doc.model(id).map(|m| m.name.clone()),
            WorkspaceItemRef::Diagram(id) => doc.diagram(id).map(|d| d.name.clone()),
            WorkspaceItemRef::Dictionary(id) => doc.dictionary(id).map(|d| d.name.clone()),
        };
        let Some(current_name) = current_name else {
            return;
        };
        let weak = cx.entity().downgrade();
        ask_name(
            t!("er.list.rename_title").to_string(),
            t!("er.workspace.prop_name").to_string(),
            current_name,
            move |name| {
                if name.trim().is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                let available = match target {
                    WorkspaceItemRef::Model(id) => doc.model_name_available(name, Some(id)),
                    WorkspaceItemRef::Diagram(id) => doc.diagram_name_available(name, Some(id)),
                    WorkspaceItemRef::Dictionary(id) => {
                        doc.dictionary_name_available(name, Some(id))
                    }
                };
                if !available {
                    return Err(t!("er.workspace.name_duplicate").to_string());
                }
                Ok(())
            },
            move |next_name, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.store.update(cx, |st, cx| {
                        st.mutate(cx, |doc| match target {
                            WorkspaceItemRef::Model(id) => {
                                if let Some(m) = doc.model_mut(id) {
                                    m.name = next_name;
                                    return true;
                                }
                                false
                            }
                            WorkspaceItemRef::Diagram(id) => {
                                if let Some(d) = doc.diagram_mut(id) {
                                    d.name = next_name;
                                    return true;
                                }
                                false
                            }
                            WorkspaceItemRef::Dictionary(id) => {
                                if let Some(d) = doc.dictionaries.iter_mut().find(|d| d.id == id) {
                                    d.name = next_name;
                                    return true;
                                }
                                false
                            }
                        });
                    });
                });
            },
            window,
            cx,
        );
    }

    fn delete_item(&mut self, target: WorkspaceItemRef, cx: &mut Context<Self>) {
        self.store.update(cx, |st, cx| {
            st.mutate(cx, |doc| match target {
                WorkspaceItemRef::Model(id) => {
                    let before = doc.models.len();
                    doc.models.retain(|m| m.id != id);
                    if doc.models.len() != before {
                        for d in &mut doc.diagrams {
                            if d.default_model_id == Some(id) {
                                d.default_model_id = doc.models.first().map(|m| m.id);
                            }
                        }
                        return true;
                    }
                    false
                }
                WorkspaceItemRef::Diagram(id) => {
                    let before = doc.diagrams.len();
                    doc.diagrams.retain(|d| d.id != id);
                    doc.diagrams.len() != before
                }
                WorkspaceItemRef::Dictionary(id) => {
                    let before = doc.dictionaries.len();
                    doc.dictionaries.retain(|d| d.id != id);
                    doc.dictionaries.len() != before
                }
            });
        });
        if self.selected == Some(target) {
            self.selected = None;
        }
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (path, is_external) = {
            let st = self.store.read(cx);
            (st.path.clone(), st.is_external)
        };
        if let Some(path) = path {
            let mut doc = self.store.read(cx).doc.clone();
            match save_workspace(&path, &mut doc) {
                Ok(()) => {
                    crate::recovery::forget(doc.id);
                    self.store.update(cx, |st, cx| {
                        st.mark_saved(path, is_external, cx);
                    });
                    if !is_external {
                        notify_model_list_changed(cx);
                    }
                    window.push_notification(t!("er.workspace.saved").to_string(), cx);
                }
                Err(err) => {
                    window.push_notification(
                        t!(
                            "er.workspace.save_failed",
                            path = path.display().to_string(),
                            error = err.to_string()
                        )
                        .to_string(),
                        cx,
                    );
                }
            }
        } else {
            self.save_as_internal(None, window, cx);
        }
    }

    fn save_as_internal(
        &mut self,
        after_save: Option<AfterSaveCb>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing: Vec<String> = list_internal_workspaces()
            .into_iter()
            .map(|e| e.name)
            .collect();
        let current_name = self.store.read(cx).doc.name.clone();
        let store = self.store.clone();
        ask_name(
            t!("er.workspace.save_title").to_string(),
            t!("er.workspace.prop_name").to_string(),
            current_name,
            move |name| {
                if name.trim().is_empty() {
                    return Err(t!("er.workspace.name_required").to_string());
                }
                if existing.iter().any(|n| n.eq_ignore_ascii_case(name.trim())) {
                    return Err(t!("er.workspace.workspace_name_duplicate").to_string());
                }
                Ok(())
            },
            move |next_name, window, cx| {
                let mut doc = store.read(cx).doc.clone();
                doc.name = next_name.clone();
                let path = internal_workspace_path(doc.id);
                match save_workspace(&path, &mut doc) {
                    Ok(()) => {
                        crate::recovery::forget(doc.id);
                        store.update(cx, |st, cx| {
                            st.doc.name = next_name;
                            st.mark_saved(path, false, cx);
                        });
                        notify_model_list_changed(cx);
                        if let Some(cb) = &after_save {
                            cb(window, cx);
                        }
                    }
                    Err(err) => {
                        window.push_notification(
                            t!(
                                "er.workspace.save_failed",
                                path = path.display().to_string(),
                                error = err.to_string()
                            )
                            .to_string(),
                            cx,
                        );
                    }
                }
            },
            window,
            cx,
        );
    }

    pub fn save_as_external(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc_name = self.store.read(cx).doc.name.clone();
        let suggested = format!("{doc_name}.nmodel");
        let dir = naviduck_model::paths::config_dir();
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        let store = self.store.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().and_then(|e| e.to_str()) != Some("nmodel") {
                path.set_extension("nmodel");
            }
            let _ = cx.update(|window, cx| {
                let mut doc = store.read(cx).doc.clone();
                match save_workspace(&path, &mut doc) {
                    Ok(()) => {
                        crate::recovery::forget(doc.id);
                        store.update(cx, |st, cx| st.mark_saved(path, true, cx));
                        window.push_notification(t!("er.workspace.saved").to_string(), cx);
                    }
                    Err(err) => {
                        window.push_notification(
                            t!(
                                "er.workspace.save_failed",
                                path = path.display().to_string(),
                                error = err.to_string()
                            )
                            .to_string(),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn ask_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel_id = PanelId::from(cx.entity_id());
        let name = self.store.read(cx).doc.name.clone();
        let weak = cx.entity().downgrade();
        let weak_dont = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let ws = weak.clone();
            let wd = weak_dont.clone();
            let wc = weak.clone();
            let footer = h_flex()
                .w_full()
                .justify_between()
                .child(
                    Button::new("er-close-dont-save")
                        .outline()
                        .label(t!("er.workspace.dont_save").to_string())
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = wd.update(cx, |this, cx| {
                                crate::recovery::forget(this.store.read(cx).doc.id);
                                this.closing_confirmed = true;
                                cx.notify();
                            });
                            window.dispatch_action(
                                Box::new(tabs::CloseTabs {
                                    panel: Some(panel_id),
                                    which: tabs::Close::This,
                                }),
                                cx,
                            );
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("er-close-cancel")
                                .outline()
                                .label(t!("er.workspace.cancel").to_string())
                                .on_click(move |_, window, cx| {
                                    let _ = wc;
                                    tabs::abort_pending_dirty_closes(panel_id, cx);
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("er-close-save")
                                .primary()
                                .label(t!("er.workspace.save").to_string())
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let _ = ws.update(cx, |this, cx| {
                                        let has_path = this.store.read(cx).path.is_some();
                                        if has_path {
                                            this.save(window, cx);
                                            if !this.store.read(cx).dirty {
                                                this.closing_confirmed = true;
                                                window.dispatch_action(
                                                    Box::new(tabs::CloseTabs {
                                                        panel: Some(panel_id),
                                                        which: tabs::Close::This,
                                                    }),
                                                    cx,
                                                );
                                            }
                                        } else {
                                            let weak_after = cx.entity().downgrade();
                                            this.save_as_internal(
                                                Some(Rc::new(move |window, cx| {
                                                    let _ = weak_after.update(cx, |t, _| {
                                                        t.closing_confirmed = true;
                                                    });
                                                    window.dispatch_action(
                                                        Box::new(tabs::CloseTabs {
                                                            panel: Some(panel_id),
                                                            which: tabs::Close::This,
                                                        }),
                                                        cx,
                                                    );
                                                })),
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }),
                        ),
                );
            dialog
                .title(t!("er.workspace.close_title").to_string())
                .child(div().child(t!("er.workspace.close_body", name = name.clone()).to_string()))
                .footer(footer)
        });
    }

    fn overview_rows(&self, cx: &App) -> Vec<OverviewRow> {
        let doc = &self.store.read(cx).doc;
        let mod_str = if doc.updated_at.is_empty() {
            "—".to_string()
        } else {
            doc.updated_at.clone()
        };
        let mut rows = Vec::new();
        if matches!(
            self.category,
            WorkspaceCategory::All | WorkspaceCategory::Model
        ) {
            for m in &doc.models {
                if self.search.matches(&m.name) {
                    let kind_label = match &m.kind {
                        crate::document::model::ModelKind::Conceptual => {
                            t!("er.new_model.conceptual").to_string()
                        }
                        crate::document::model::ModelKind::Logical => {
                            t!("er.new_model.logical").to_string()
                        }
                        crate::document::model::ModelKind::Physical(spec) => {
                            format!("{} ({})", t!("er.new_model.physical"), spec.target_driver)
                        }
                    };
                    rows.push(OverviewRow {
                        item: WorkspaceItemRef::Model(m.id),
                        name: m.name.clone(),
                        kind_label,
                        icon: "boxes",
                        icon_color: |p| p.icon_purple,
                        modified: mod_str.clone(),
                    });
                }
            }
        }
        if matches!(
            self.category,
            WorkspaceCategory::All | WorkspaceCategory::Diagram
        ) {
            for d in &doc.diagrams {
                if self.search.matches(&d.name) {
                    rows.push(OverviewRow {
                        item: WorkspaceItemRef::Diagram(d.id),
                        name: d.name.clone(),
                        kind_label: t!("er.workspace.filter_diagram").to_string(),
                        icon: "workflow",
                        icon_color: |p| p.icon_blue,
                        modified: mod_str.clone(),
                    });
                }
            }
        }
        if matches!(
            self.category,
            WorkspaceCategory::All | WorkspaceCategory::Dictionary
        ) {
            for dict in &doc.dictionaries {
                if self.search.matches(&dict.name) {
                    rows.push(OverviewRow {
                        item: WorkspaceItemRef::Dictionary(dict.id),
                        name: dict.name.clone(),
                        kind_label: t!("er.workspace.filter_dictionary").to_string(),
                        icon: "file-text",
                        icon_color: |p| p.icon_teal,
                        modified: mod_str.clone(),
                    });
                }
            }
        }
        rows.sort_by(|a, b| {
            let ord = match self.sort_col {
                SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortCol::Kind => a.kind_label.cmp(&b.kind_label),
                SortCol::Modified => a.modified.cmp(&b.modified),
            };
            if self.sort_asc { ord } else { ord.reverse() }
        });
        rows
    }

    fn show_search_options_menu(
        &self,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        NativeMenu::new()
            .menu(
                format!(
                    "{}{}",
                    if self.search.ignore_case { "✓ " } else { "" },
                    t!("er.workspace.search_ignore_case")
                ),
                Box::new(WsToggleSearchCase),
            )
            .separator()
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::Contains {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_contains")
                ),
                Box::new(WsSetSearchMode {
                    mode: "contains".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::StartsWith {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_starts_with")
                ),
                Box::new(WsSetSearchMode {
                    mode: "starts_with".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::WholeWord {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_whole_word")
                ),
                Box::new(WsSetSearchMode {
                    mode: "whole_word".into(),
                }),
            )
            .menu(
                format!(
                    "{}{}",
                    if self.search.mode == SearchMatchMode::EndsWith {
                        "✓ "
                    } else {
                        ""
                    },
                    t!("er.workspace.search_ends_with")
                ),
                Box::new(WsSetSearchMode {
                    mode: "ends_with".into(),
                }),
            )
            .show(position, window, cx);
    }

    fn show_item_context_menu(
        &self,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        NativeMenu::new()
            .menu(
                t!("er.workspace.overview_tab").to_string(),
                Box::new(WsOpenSelected),
            )
            .separator()
            .menu(
                t!("er.list.rename").to_string(),
                Box::new(RenameWorkspaceItem),
            )
            .menu(
                t!("er.list.delete").to_string(),
                Box::new(DeleteWorkspaceItem),
            )
            .show(position, window, cx);
    }

    fn render_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let total_count =
            store.doc.models.len() + store.doc.diagrams.len() + store.doc.dictionaries.len();
        let rows = self.overview_rows(cx);

        h_flex()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(total_count == 0, |col| {
                        col.items_center().justify_center().p_6().child(
                            v_flex()
                                .max_w(tokens::Pt(460.).rems())
                                .gap_3()
                                .items_center()
                                .child(
                                    lucide("workflow")
                                        .size(tokens::Pt(36.).rems())
                                        .text_color(p.icon_blue),
                                )
                                .child(
                                    div()
                                        .text_size(tokens::font::SIZE_BODY.rems())
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(t!("er.workspace.empty_guide_title").to_string()),
                                )
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .text_color(p.label_secondary)
                                        .child(format!("• {}", t!("er.workspace.empty_guide_1")))
                                        .child(format!("• {}", t!("er.workspace.empty_guide_2")))
                                        .child(format!("• {}", t!("er.workspace.empty_guide_3"))),
                                )
                                .child(
                                    h_flex()
                                        .pt_2()
                                        .gap_2()
                                        .child(
                                            Button::new("er-ws-empty-new-model")
                                                .primary()
                                                .icon(lucide("boxes"))
                                                .label(t!("er.workspace.new_model").to_string())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.new_model_dialog(window, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("er-ws-empty-new-diagram")
                                                .outline()
                                                .icon(lucide("workflow"))
                                                .label(t!("er.workspace.new_diagram").to_string())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.new_diagram_dialog(window, cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                    .when(total_count > 0 && self.view_mode == OverviewViewMode::Detail, |col| {
                        col.child(
                            h_flex()
                                .h(tokens::model::WORKSPACE_LIST_HEADER_HEIGHT.rems())
                                .flex_shrink_0()
                                .px_3()
                                .gap_2()
                                .items_center()
                                .border_b_1()
                                .border_color(p.separator)
                                .bg(p.window_bg)
                                .text_size(tokens::font::SIZE_SMALL.rems())
                                .text_color(p.label_secondary)
                                .child(
                                    div()
                                        .id("er-ws-sort-name")
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.sort_col == SortCol::Name {
                                                this.sort_asc = !this.sort_asc;
                                            } else {
                                                this.sort_col = SortCol::Name;
                                                this.sort_asc = true;
                                            }
                                            cx.notify();
                                        }))
                                        .child(t!("er.workspace.col_name").to_string()),
                                )
                                .child(
                                    div()
                                        .id("er-ws-sort-kind")
                                        .w(tokens::Pt(160.).rems())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.sort_col == SortCol::Kind {
                                                this.sort_asc = !this.sort_asc;
                                            } else {
                                                this.sort_col = SortCol::Kind;
                                                this.sort_asc = true;
                                            }
                                            cx.notify();
                                        }))
                                        .child(t!("er.workspace.col_kind").to_string()),
                                )
                                .child(
                                    div()
                                        .id("er-ws-sort-modified")
                                        .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.sort_col == SortCol::Modified {
                                                this.sort_asc = !this.sort_asc;
                                            } else {
                                                this.sort_col = SortCol::Modified;
                                                this.sort_asc = true;
                                            }
                                            cx.notify();
                                        }))
                                        .child(t!("er.workspace.col_modified").to_string()),
                                ),
                        )
                        .child(
                            v_flex()
                                .id("er-ws-detail-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .children(rows.into_iter().enumerate().map(|(ix, row)| {
                                    let is_sel = self.selected == Some(row.item);
                                    let item_ref = row.item;
                                    let item_open = row.item;
                                    let item_ctx = row.item;
                                    h_flex()
                                        .id(("er-ws-detail-row", ix))
                                        .test_support()
                                        .h(tokens::model::WORKSPACE_LIST_ROW_HEIGHT.rems())
                                        .px_3()
                                        .gap_2()
                                        .items_center()
                                        .bg(if is_sel {
                                            p.row_selected
                                        } else if ix % 2 == 1 {
                                            p.row_alt
                                        } else {
                                            p.control_bg
                                        })
                                        .border_b_1()
                                        .border_color(p.separator)
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                this.selected = Some(item_ref);
                                                if ev.click_count >= 2 {
                                                    this.open_item(item_open, window, cx);
                                                }
                                                cx.notify();
                                            }),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                this.selected = Some(item_ctx);
                                                this.show_item_context_menu(ev.position, window, cx);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1p5()
                                                .items_center()
                                                .child(
                                                    lucide(row.icon)
                                                        .size(tokens::navigator::ROW_ICON.rems())
                                                        .text_color((row.icon_color)(&p)),
                                                )
                                                .child(truncated(("er-ws-row-name", ix), row.name)),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::Pt(160.).rems())
                                                .min_w_0()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(p.label_secondary)
                                                .child(truncated(
                                                    ("er-ws-row-kind", ix),
                                                    row.kind_label,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w(tokens::list::DETAIL_COLUMN_WIDTH.rems())
                                                .min_w_0()
                                                .text_size(tokens::font::SIZE_SMALL.rems())
                                                .text_color(p.label_secondary)
                                                .child(truncated(
                                                    ("er-ws-row-mod", ix),
                                                    row.modified,
                                                )),
                                        )
                                })),
                        )
                    })
                    .when(total_count > 0 && self.view_mode == OverviewViewMode::Icon, |col| {
                        col.child(
                            h_flex()
                                .id("er-ws-icon-grid")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .flex_wrap()
                                .items_start()
                                .content_start()
                                .p_3()
                                .gap_2()
                                .children(self.overview_rows(cx).into_iter().enumerate().map(
                                    |(ix, row)| {
                                        let is_sel = self.selected == Some(row.item);
                                        let item_ref = row.item;
                                        let item_open = row.item;
                                        let item_ctx = row.item;
                                        v_flex()
                                            .id(("er-ws-icon-tile", ix))
                                            .test_support()
                                            .w(tokens::model::WORKSPACE_ICON_TILE_WIDTH.rems())
                                            .h(tokens::model::WORKSPACE_ICON_TILE_HEIGHT.rems())
                                            .p_2()
                                            .gap_1p5()
                                            .items_center()
                                            .justify_center()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(if is_sel {
                                                p.accent
                                            } else {
                                                p.separator
                                            })
                                            .bg(if is_sel {
                                                p.row_selected
                                            } else {
                                                p.control_bg
                                            })
                                            .cursor_pointer()
                                            .hover(|s| if is_sel { s } else { s.bg(p.fill) })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                    this.selected = Some(item_ref);
                                                    if ev.click_count >= 2 {
                                                        this.open_item(item_open, window, cx);
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                    this.selected = Some(item_ctx);
                                                    this.show_item_context_menu(ev.position, window, cx);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                lucide(row.icon)
                                                    .size(tokens::Pt(28.).rems())
                                                    .text_color((row.icon_color)(&p)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .text_center()
                                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                                    .child(truncated(("er-ws-tile-name", ix), row.name)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .text_center()
                                                    .text_size(tokens::font::SIZE_SMALL.rems())
                                                    .text_color(p.label_secondary)
                                                    .child(truncated(("er-ws-tile-kind", ix), row.kind_label)),
                                            )
                                    },
                                )),
                        )
                    }),
            )
            .when(self.show_properties, |row| {
                row.child(self.render_overview_properties(cx))
            })
    }

    fn render_overview_properties(&self, cx: &App) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let doc = &store.doc;
        let path_str = store
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "—".to_string());

        let mut pane = v_flex()
            .id("er-ws-overview-props")
            .w(tokens::model::PROPERTY_PANE_WIDTH.rems())
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(p.separator)
            .bg(p.control_bg)
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(p.label_secondary)
                    .child(t!("er.workspace.prop_title").to_string()),
            );

        let add_prop = |id: &'static str, label: String, val: String| -> FormRow {
            FormRow::new(
                label,
                div()
                    .min_w_0()
                    .text_size(tokens::font::SIZE_SMALL.rems())
                    .child(truncated(id, val)),
            )
            .hug_label()
        };
        match self.selected {
            Some(WorkspaceItemRef::Model(id)) if doc.model(id).is_some() => {
                let m = doc.model(id).expect("checked");
                let kind_str = match &m.kind {
                    crate::document::model::ModelKind::Conceptual => {
                        t!("er.new_model.conceptual").to_string()
                    }
                    crate::document::model::ModelKind::Logical => {
                        t!("er.new_model.logical").to_string()
                    }
                    crate::document::model::ModelKind::Physical(_) => {
                        t!("er.new_model.physical").to_string()
                    }
                };
                pane = pane
                    .child(add_prop(
                        "er-ws-prop-name",
                        t!("er.workspace.prop_name").to_string(),
                        m.name.clone(),
                    ))
                    .child(add_prop(
                        "er-ws-prop-kind",
                        t!("er.workspace.prop_kind").to_string(),
                        kind_str,
                    ));
                if let Some(driver) = m.kind.target_driver() {
                    pane = pane.child(add_prop(
                        "er-ws-prop-target",
                        t!("er.workspace.prop_target").to_string(),
                        format!("{} {}", driver, m.kind.target_version().unwrap_or("")),
                    ));
                }
            }
            Some(WorkspaceItemRef::Diagram(id)) if doc.diagram(id).is_some() => {
                let d = doc.diagram(id).expect("checked");
                let dm = d
                    .default_model_id
                    .and_then(|mid| doc.model(mid))
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| "—".to_string());
                pane = pane
                    .child(add_prop(
                        "er-ws-prop-name",
                        t!("er.workspace.prop_name").to_string(),
                        d.name.clone(),
                    ))
                    .child(add_prop(
                        "er-ws-prop-kind",
                        t!("er.workspace.prop_kind").to_string(),
                        t!("er.workspace.filter_diagram").to_string(),
                    ))
                    .child(add_prop(
                        "er-ws-prop-model",
                        t!("er.workspace.prop_model").to_string(),
                        dm,
                    ));
            }
            Some(WorkspaceItemRef::Dictionary(id)) if doc.dictionary(id).is_some() => {
                let dict = doc.dictionary(id).expect("checked");
                pane = pane
                    .child(add_prop(
                        "er-ws-prop-name",
                        t!("er.workspace.prop_name").to_string(),
                        dict.name.clone(),
                    ))
                    .child(add_prop(
                        "er-ws-prop-kind",
                        t!("er.workspace.prop_kind").to_string(),
                        t!("er.workspace.filter_dictionary").to_string(),
                    ));
            }
            _ => {
                pane = pane
                    .child(add_prop(
                        "er-ws-prop-name",
                        t!("er.workspace.prop_name").to_string(),
                        doc.name.clone(),
                    ))
                    .child(add_prop(
                        "er-ws-prop-path",
                        t!("er.workspace.prop_path").to_string(),
                        path_str,
                    ));
            }
        }
        pane
    }
}

impl Render for ModelWorkspacePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let doc = self.store.read(cx).doc.clone();
        let active_tab = self.active_tab;

        let inner_tab_chips: Vec<(usize, String, &'static str)> = std::iter::once((
            0usize,
            t!("er.workspace.overview_tab").to_string(),
            "layout-grid",
        ))
        .chain(self.inner_tabs.iter().enumerate().map(|(ix, t)| {
            let (label, icon) = match t {
                OpenInnerTab::Model(id, _) => (
                    doc.model(*id)
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| "Model".into()),
                    "boxes",
                ),
                OpenInnerTab::Diagram(id, _) => (
                    doc.diagram(*id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| "Diagram".into()),
                    "workflow",
                ),
                OpenInnerTab::Dictionary(id, _) => (
                    doc.dictionary(*id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| "Dictionary".into()),
                    "file-text",
                ),
            };
            (ix + 1, label, icon)
        }))
        .collect();

        let active_child = match self
            .active_tab
            .checked_sub(1)
            .and_then(|ix| self.inner_tabs.get(ix))
        {
            None => self.render_overview(cx).into_any_element(),
            Some(OpenInnerTab::Model(_, view)) => view.clone().into_any_element(),
            Some(OpenInnerTab::Diagram(_, view)) => view.clone().into_any_element(),
            Some(OpenInnerTab::Dictionary(_, view)) => view.clone().into_any_element(),
        };
        let presentation_mode = self.is_presentation_mode(cx);

        v_flex()
            .id("model-workspace-panel")
            .track_focus(&self.focus_handle)
            .key_context("ModelWorkspace")
            .size_full()
            .bg(p.window_bg)
            .on_action(cx.listener(|this, _: &SaveWorkspace, window, cx| this.save(window, cx)))
            .on_action(cx.listener(|this, _: &SaveWorkspaceAs, window, cx| {
                this.save_as_internal(None, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &SaveWorkspaceAsExternal, window, cx| {
                    this.save_as_external(window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &NewModelItem, window, cx| this.new_model_dialog(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewDiagramItem, window, cx| {
                this.new_diagram_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewDictionaryItem, window, cx| {
                this.new_dictionary_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &RenameWorkspaceItem, window, cx| {
                if let Some(sel) = this.selected {
                    this.rename_item(sel, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteWorkspaceItem, _, cx| {
                if let Some(sel) = this.selected {
                    this.delete_item(sel, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleProperties, _, cx| {
                this.show_properties = !this.show_properties;
                if let Some(d) = this.active_diagram_editor() {
                    let s = !d.read(cx).show_properties;
                    d.update(cx, |v, cx| v.set_show_properties(s, cx));
                } else if let Some(m) = this.active_model_editor() {
                    let s = !m.read(cx).show_properties;
                    m.update(cx, |v, cx| v.set_show_properties(s, cx));
                }
                this.sync_menu_surface(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &WsToggleSearchCase, _, cx| {
                this.search.ignore_case = !this.search.ignore_case;
                cx.notify();
            }))
            .on_action(cx.listener(|this, act: &WsSetSearchMode, _, cx| {
                this.search.mode = match act.mode.as_str() {
                    "starts_with" => SearchMatchMode::StartsWith,
                    "whole_word" => SearchMatchMode::WholeWord,
                    "ends_with" => SearchMatchMode::EndsWith,
                    _ => SearchMatchMode::Contains,
                };
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &WsOpenSelected, window, cx| {
                if let Some(sel) = this.selected {
                    this.open_item(sel, window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "enter"
                    && this.active_tab == 0
                    && let Some(sel) = this.selected
                {
                    this.open_item(sel, window, cx);
                    cx.stop_propagation();
                }
            }))
            .when(!presentation_mode, |root| {
                root.child(
                    h_flex()
                        .h(tokens::model::WORKSPACE_TOPBAR_HEIGHT.rems())
                        .flex_shrink_0()
                        .px_2()
                        .gap_2()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .flex_shrink_0()
                                .child(
                                    Button::new("er-ws-new-model")
                                        .xsmall()
                                        .outline()
                                        .icon(lucide("boxes"))
                                        .label(t!("er.workspace.new_model").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.new_model_dialog(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-ws-new-diagram")
                                        .xsmall()
                                        .outline()
                                        .icon(lucide("workflow"))
                                        .label(t!("er.workspace.new_diagram").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.new_diagram_dialog(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-ws-new-dict")
                                        .xsmall()
                                        .ghost()
                                        .icon(lucide("file-text"))
                                        .label(t!("er.workspace.new_dictionary").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.new_dictionary_dialog(window, cx);
                                        })),
                                )
                                .when(active_tab == 0, |bar| {
                                    bar.child(
                                        div()
                                            .h(tokens::Pt(16.).rems())
                                            .w(tokens::Pt(1.).rems())
                                            .mx_0p5()
                                            .bg(p.separator),
                                    )
                                    .children(
                                        [
                                            (
                                                WorkspaceCategory::All,
                                                "er-ws-cat-all",
                                                t!("er.workspace.filter_all").to_string(),
                                            ),
                                            (
                                                WorkspaceCategory::Model,
                                                "er-ws-cat-model",
                                                t!("er.workspace.filter_model").to_string(),
                                            ),
                                            (
                                                WorkspaceCategory::Diagram,
                                                "er-ws-cat-diagram",
                                                t!("er.workspace.filter_diagram").to_string(),
                                            ),
                                            (
                                                WorkspaceCategory::Dictionary,
                                                "er-ws-cat-dict",
                                                t!("er.workspace.filter_dictionary").to_string(),
                                            ),
                                        ]
                                        .into_iter()
                                        .map(
                                            |(cat, id, lbl)| {
                                                let active = self.category == cat;
                                                Button::new(id)
                                                    .xsmall()
                                                    .map(|b| {
                                                        if active { b.primary() } else { b.ghost() }
                                                    })
                                                    .label(lbl)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_category(cat, cx);
                                                    }))
                                            },
                                        ),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .justify_end()
                                .gap_1()
                                .items_center()
                                .when(active_tab == 0, |right| {
                                    right
                                    .child(
                                        Button::new("er-ws-view-detail")
                                            .xsmall()
                                            .flex_shrink_0()
                                            .map(|b| {
                                                if self.view_mode == OverviewViewMode::Detail {
                                                    b.primary()
                                                } else {
                                                    b.ghost()
                                                }
                                            })
                                            .icon(lucide("list"))
                                            .tooltip(t!("er.workspace.view_detail").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_view_mode(OverviewViewMode::Detail, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("er-ws-view-icon")
                                            .xsmall()
                                            .flex_shrink_0()
                                            .map(|b| {
                                                if self.view_mode == OverviewViewMode::Icon {
                                                    b.primary()
                                                } else {
                                                    b.ghost()
                                                }
                                            })
                                            .icon(lucide("layout-grid"))
                                            .tooltip(t!("er.workspace.view_icon").to_string())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_view_mode(OverviewViewMode::Icon, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(tokens::Pt(72.).rems())
                                            .max_w(tokens::model::WORKSPACE_SEARCH_WIDTH.rems())
                                            .child(Input::new(&self.search_input).small()),
                                    )
                                    .child(
                                        Button::new("er-ws-search-opts")
                                            .xsmall()
                                            .flex_shrink_0()
                                            .ghost()
                                            .icon(lucide("funnel"))
                                            .on_click(cx.listener(
                                                |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                                    this.show_search_options_menu(
                                                        ev.position(),
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            )),
                                    )
                                })
                                .child(
                                    Button::new("er-ws-save")
                                        .xsmall()
                                        .flex_shrink_0()
                                        .ghost()
                                        .icon(lucide("save"))
                                        .tooltip(t!("er.workspace.save").to_string())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.save(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("er-ws-toggle-props")
                                        .xsmall()
                                        .flex_shrink_0()
                                        .map(|b| {
                                            if self.show_properties {
                                                b.primary()
                                            } else {
                                                b.ghost()
                                            }
                                        })
                                        .icon(lucide("panel-right"))
                                        .tooltip(t!("er.workspace.prop_title").to_string())
                                        .on_click(cx.listener(|_this, _, window, cx| {
                                            window.dispatch_action(Box::new(ToggleProperties), cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .id("er-ws-inner-tabs")
                        .h(tokens::result::TAB_HEIGHT.rems())
                        .flex_shrink_0()
                        .px_2()
                        .gap_1()
                        .items_center()
                        .border_b_1()
                        .border_color(p.separator)
                        .bg(p.control_bg)
                        .children(inner_tab_chips.into_iter().map(|(ix, label, icon)| {
                            let active = active_tab == ix;
                            h_flex()
                                .id(("er-ws-inner-tab", ix))
                                .test_support()
                                .h(tokens::Pt(22.).rems())
                                .px_2()
                                .gap_1()
                                .items_center()
                                .rounded_sm()
                                .bg(if active {
                                    p.chrome_active
                                } else {
                                    p.control_bg
                                })
                                .hover(|s| if active { s } else { s.bg(p.fill) })
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.active_tab = ix;
                                        this.sync_menu_surface(cx);
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Middle,
                                    cx.listener(move |this, _, _, cx| {
                                        if ix > 0 {
                                            this.close_inner_tab(ix, cx);
                                        }
                                    }),
                                )
                                .child(lucide(icon).size(tokens::Pt(12.).rems()))
                                .child(
                                    div()
                                        .max_w(tokens::Pt(140.).rems())
                                        .min_w_0()
                                        .text_size(tokens::font::SIZE_SMALL.rems())
                                        .child(truncated(("er-ws-tab-lbl", ix), label)),
                                )
                                .when(ix > 0, |chip| {
                                    chip.child(
                                        div()
                                            .id(("er-ws-tab-close", ix))
                                            .p_0p5()
                                            .rounded_sm()
                                            .hover(|s| s.bg(p.fill))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.close_inner_tab(ix, cx);
                                                }),
                                            )
                                            .child(lucide("x").size(tokens::Pt(11.).rems())),
                                    )
                                })
                        })),
                )
            })
            .child(div().flex_1().min_h_0().size_full().child(active_child))
            .into_any_element()
    }
}

#[allow(dead_code)]
fn _keep_import_used(ms: i64) -> String {
    format_modified_ms(ms)
}
