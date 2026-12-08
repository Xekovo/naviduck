//! Pre-implementation technical verification for M5 Slice 3 (`03-plugin-api.md` §1.2.2, §8):
//! Verifies `ShellRoot` vs `gpui_component::Root` (`gpui_base::Root` + `WindowState`) coexistence,
//! `ScriptView` behavior inside `DockArea`, multi-generation `ShellRuntime` cleanup, theme refresh,
//! and outer dialog focus/Escape preservation.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, DockSkin, Panel, PanelEvent, panel_handle,
};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_shell::policy::{self, Policy};
use gpui_shell::{Capabilities, ScriptView, ShellRoot, ShellRuntime};

struct PolicyReset;
impl Drop for PolicyReset {
    fn drop(&mut self) {
        policy::set_default(Policy::new());
    }
}

struct TestScriptDockPanel {
    name: &'static str,
    view: Entity<ScriptView>,
    focus_handle: FocusHandle,
}

impl TestScriptDockPanel {
    fn new(name: &'static str, view: Entity<ScriptView>, cx: &mut Context<Self>) -> Self {
        Self {
            name,
            view,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for TestScriptDockPanel {}

impl Focusable for TestScriptDockPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for TestScriptDockPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

impl Panel for TestScriptDockPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Verify Panel"
    }
}

impl Render for TestScriptDockPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .child(self.view.clone())
    }
}

struct DockHost {
    dock: Entity<DockArea>,
    _skin: Rc<DockSkin>,
}

impl DockHost {
    fn new(dock: Entity<DockArea>, skin: Rc<DockSkin>) -> Self {
        Self { dock, _skin: skin }
    }
}

impl Render for DockHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.dock.clone())
    }
}

struct NestedShellRootProbe {
    shell_root: Entity<ShellRoot>,
    found_tooltip_overlay: bool,
}

impl Render for NestedShellRootProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.found_tooltip_overlay = ShellRoot::tooltip_overlay(window, cx).is_some();
        div().size_full().child(self.shell_root.clone())
    }
}

fn write_files(dir: &PathBuf, files: &[(&str, &str)]) {
    std::fs::create_dir_all(dir).unwrap();
    for (rel, body) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, body).unwrap();
    }
}

#[gpui_kit::test]
fn nested_shell_root_is_unreachable_by_shell_root_find(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("naviduck-verify-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_files(
        &dir,
        &[
            (
                "gpui-shell.json",
                r#"{"id":"verify.nested","name":"Nested","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            ),
            (
                "main.js",
                r#"
import { View, div } from "gpui-kit";
export default class Nested extends View {
    render() { return div().child("nested"); }
}
"#,
            ),
        ],
    );

    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
    });

    let (handle, probe) = cx
        .update(|cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    // raw-px: headless verification window bounds
                    size(px(800.), px(600.)),
                    cx,
                ))),
                show: false,
                ..Default::default()
            };
            gpui_kit::open_window(opts, cx, |window, cx| {
                let runtime = ShellRuntime::new_isolated().unwrap();
                let policy = Policy::new()
                    .with_application("verify.nested")
                    .with_capabilities(Capabilities::new());
                policy::set_default(policy);
                let _guard = PolicyReset;
                let loaded = runtime.load_application(&dir, "main.js").unwrap();
                let script_view = runtime.mount_application(&loaded, window, cx).unwrap();
                let shell_root = cx.new(|cx| ShellRoot::new(script_view.into(), window, cx));
                cx.new(|_| NestedShellRootProbe {
                    shell_root,
                    found_tooltip_overlay: true,
                })
            })
        })
        .unwrap();

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();

    let found = cx.update(|cx| probe.read(cx).found_tooltip_overlay);
    assert!(
        !found,
        "ShellRoot::find must return None when ShellRoot is nested below gpui_base::Root's primary view"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn script_view_in_dock_area_coexists_with_root_theme_dialogs_and_multi_gen_cleanup(
    cx: &mut TestAppContext,
) {
    let dir = std::env::temp_dir().join(format!("naviduck-verify-dock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_files(
        &dir,
        &[
            (
                "gpui-shell.json",
                r#"{"id":"verify.dock","name":"DockVerify","version":"1.0.0","shell-version":"0.8.1","entry":"main.js"}"#,
            ),
            (
                "main.js",
                r#"
import { View } from "gpui-kit";
export default class BgService extends View {
    init(_p, cx) {
        globalThis.__bg_alive = true;
        cx.spawn(async () => {
            await new Promise(() => {});
        });
    }
    render() { return null; }
}
"#,
            ),
            (
                "panels/explorer.js",
                r#"
import { View, div } from "gpui-kit";
import { Button, v_flex } from "gpui-base";
export default class ExplorerPanel extends View {
    init() {
        this.count = 0;
        this.toastAttemptError = "";
    }
    render(_p, cx) {
        return v_flex()
            .child(div().child("count:" + this.count))
            .child(
                Button.new("verify-inc")
                    .child("Increment:" + this.count)
                    .on_click(() => {
                        this.count += 1;
                        cx.notify();
                    })
            )
            .child(
                Button.new("verify-toast")
                    .child(this.toastAttemptError ? "ToastCaught" : "TryShellToast")
                    .on_click(() => {
                        try {
                            cx.toast("nope");
                        } catch (e) {
                            this.toastAttemptError = String(e);
                            cx.notify();
                        }
                    })
            );
    }
}
"#,
            ),
        ],
    );

    cx.update(|cx| {
        gpui_kit::init(cx);
        naviduck_ui::theme::init(cx);
        cx.set_reduce_motion(true);
    });

    let mut runtime_slot: Option<Rc<ShellRuntime>> = None;
    let mut bg_view_slot: Option<Entity<ScriptView>> = None;
    let mut panel_view_slot: Option<Entity<ScriptView>> = None;
    let mut dock_slot: Option<Entity<DockArea>> = None;

    let (handle, _) = cx
        .update(|cx| {
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    // raw-px: headless verification window bounds
                    size(px(1024.), px(768.)),
                    cx,
                ))),
                show: false,
                ..Default::default()
            };
            gpui_kit::open_window(opts, cx, |window, cx| {
                let (dock, skin) = DockSkin::dock_area("verify-dock", Some(1), window, cx);
                let runtime = ShellRuntime::new_isolated().unwrap();
                let policy = Policy::new()
                    .with_application("verify.dock")
                    .with_capabilities(Capabilities::new());
                policy::set_default(policy);
                let _guard = PolicyReset;

                let loaded_bg = runtime.load_application(&dir, "main.js").unwrap();
                let bg_view = runtime.mount_application(&loaded_bg, window, cx).unwrap();

                let loaded_panel = runtime
                    .load_application(&dir, "panels/explorer.js")
                    .unwrap();
                let panel_view = runtime
                    .mount_application(&loaded_panel, window, cx)
                    .unwrap();
                let dock_panel = cx.new(|cx| {
                    TestScriptDockPanel::new("plugin:verify.dock/explorer", panel_view.clone(), cx)
                });

                dock.update(cx, |area, cx| {
                    area.set_dock(
                        DockPlacement::Right,
                        DockLayout::tabs().panel_view(panel_handle(dock_panel), cx),
                        window,
                        cx,
                    );
                    // raw-px: test dock width
                    area.set_dock_size(DockPlacement::Right, px(280.), window, cx);
                });

                runtime_slot = Some(runtime);
                bg_view_slot = Some(bg_view);
                panel_view_slot = Some(panel_view);
                dock_slot = Some(dock.clone());
                cx.new(|_| DockHost::new(dock, skin))
            })
        })
        .unwrap();

    let panel_view = panel_view_slot.unwrap();
    let dock = dock_slot.unwrap();

    // 1. Render and click JS button inside DockArea without ShellRoot.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(panel_view.read(cx).build_error().is_none());
        assert!(panel_view.read(cx).snapshot().is_some());
        window.click("verify-inc", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(panel_view.read(cx).snapshot().is_some());
        assert!(panel_view.read(cx).build_error().is_none());
        // Clicking cx.toast() without ShellRoot is caught gracefully, never panicking.
        window.click("verify-toast", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            panel_view.read(cx).build_error().is_none(),
            "JS error must be caught without breaking ScriptView"
        );
    })
    .unwrap();

    // 2. Outer gpui_component::Root dialog opens over DockArea + ScriptView and Escape dismisses cleanly.
    cx.update_window(handle, |_, window, cx| {
        window.open_dialog(cx, |dialog, _, _| {
            dialog.title("Outer Dialog").child("Body")
        });
        window.render_frame(cx);
        assert!(window.has_active_dialog(cx));
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !window.has_active_dialog(cx),
            "Escape must dismiss outer Root dialog without ShellRoot interference"
        );
    })
    .unwrap();

    // 3. Appearance toggle + refresh_windows updates ScriptView cleanly.
    cx.update_window(handle, |_, window, cx| {
        Theme::change(ThemeMode::Dark, Some(window), cx);
        cx.refresh_windows();
        window.render_frame(cx);
        assert!(panel_view.read(cx).build_error().is_none());
        Theme::change(ThemeMode::Light, Some(window), cx);
        cx.refresh_windows();
        window.render_frame(cx);
        assert!(panel_view.read(cx).build_error().is_none());
    })
    .unwrap();

    // 4. Closing the panel view drops its generation while keeping bg_view & runtime alive.
    let bg_view = bg_view_slot.unwrap();
    cx.update_window(handle, |_, window, cx| {
        dock.update(cx, |area, cx| {
            area.remove_dock(DockPlacement::Right, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    drop(panel_view);
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(bg_view.read(cx).build_error().is_none());
    });

    // 5. Clean teardown order: drop views before runtime.
    cx.update_window(handle, |_, window, _| {
        window.remove_window();
    })
    .unwrap();
    drop(bg_view);
    cx.run_until_parked();
    drop(runtime_slot);

    let _ = std::fs::remove_dir_all(&dir);
}
