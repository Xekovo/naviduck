//! Offscreen diagram export (PNG/SVG/JPG/PDF) with cancelable progress and macOS printing
//! (`F-MDL-009`, 70-models-er.md §11).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gpui_kit::component::button::Button;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use naviduck_ui::diagram::export::{
    EXPORT_SCALE, JPEG_QUALITY, to_jpeg, to_pdf_with_progress, to_png, to_svg,
};
use naviduck_ui::diagram::sample::SceneTheme;
use naviduck_ui::diagram::scene::Scene;
use naviduck_ui::{palette, tokens};
use naviduck_util::diagram::Size;
use rust_i18n::t;
use uuid::Uuid;

use crate::actions::DiagramPrintHook;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagramExportFormat {
    Png,
    Svg,
    Jpg,
    Pdf,
}

impl DiagramExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Jpg => "jpg",
            Self::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Svg => "SVG",
            Self::Jpg => "JPG",
            Self::Pdf => "PDF",
        }
    }

    pub fn encode(
        self,
        scene: &Scene,
        paper_size: Size,
        cancel: &AtomicBool,
        done_pages: &AtomicUsize,
        total_pages: &AtomicUsize,
    ) -> Result<Vec<u8>, String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("canceled".to_string());
        }
        match self {
            Self::Svg => {
                total_pages.store(1, Ordering::Relaxed);
                let out = to_svg(scene).into_bytes();
                done_pages.store(1, Ordering::Relaxed);
                Ok(out)
            }
            Self::Png => {
                total_pages.store(1, Ordering::Relaxed);
                let out = to_png(scene, EXPORT_SCALE).map_err(|e| e.to_string())?;
                done_pages.store(1, Ordering::Relaxed);
                Ok(out)
            }
            Self::Jpg => {
                total_pages.store(1, Ordering::Relaxed);
                let out = to_jpeg(scene, EXPORT_SCALE, JPEG_QUALITY).map_err(|e| e.to_string())?;
                done_pages.store(1, Ordering::Relaxed);
                Ok(out)
            }
            Self::Pdf => to_pdf_with_progress(
                scene,
                paper_size.width,
                paper_size.height,
                EXPORT_SCALE,
                cancel,
                |done, total| {
                    total_pages.store(total, Ordering::Relaxed);
                    done_pages.store(done, Ordering::Relaxed);
                },
            )
            .map_err(|e| e.to_string()),
        }
    }
}

/// Writes `bytes` to a temporary sibling file and atomically replaces `path`.
/// On cancel or failure, removes any temporary file without leaving a partial target.
pub fn write_atomic_export(path: &Path, bytes: &[u8], cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("canceled".to_string());
    }
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Err(format!("invalid export path: {}", path.display()));
    };
    if !parent.exists() {
        return Err(format!(
            "target directory does not exist: {}",
            parent.display()
        ));
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("diagram");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4().simple()));
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("canceled".to_string());
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.to_string());
    }
    Ok(())
}

pub fn ensure_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    let matches = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case(ext) || (ext == "jpg" && e.eq_ignore_ascii_case("jpeg"))
    });
    if !matches {
        path.set_extension(ext);
    }
    path
}

struct ExportProgressView {
    format: DiagramExportFormat,
    target_name: String,
    cancel: Arc<AtomicBool>,
    done_pages: Arc<AtomicUsize>,
    total_pages: Arc<AtomicUsize>,
    error: Option<String>,
}

impl Render for ExportProgressView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let done = self.done_pages.load(Ordering::Relaxed);
        let total = self.total_pages.load(Ordering::Relaxed).max(1);
        let pct = ((done as f32 / total as f32) * 100.0).clamp(0.0, 100.0);
        let cancel = self.cancel.clone();
        v_flex()
            .id("er-diagram-export-progress")
            .w_full()
            .gap_3()
            .child(
                div()
                    .text_size(tokens::font::SIZE_BODY.rems())
                    .text_color(p.label)
                    .child(
                        t!(
                            "er.diagram.exporting_file",
                            format = self.format.label(),
                            name = self.target_name.clone()
                        )
                        .to_string(),
                    ),
            )
            .when(self.error.is_none(), |col| {
                col.child(Progress::new("er-diagram-export-bar").value(pct))
                    .child(
                        div()
                            .text_size(tokens::font::SIZE_SMALL.rems())
                            .text_color(p.label_secondary)
                            .child(if total > 1 {
                                t!(
                                    "er.diagram.export_page_progress",
                                    done = done,
                                    total = total
                                )
                                .to_string()
                            } else {
                                t!("er.diagram.export_rendering").to_string()
                            }),
                    )
            })
            .when_some(self.error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(tokens::font::SIZE_SMALL.rems())
                        .text_color(p.danger)
                        .child(err),
                )
            })
            .child(
                h_flex().justify_end().gap_2().child(
                    Button::new("er-diagram-export-cancel")
                        .label(if self.error.is_some() {
                            t!("er.diagram.close").to_string()
                        } else {
                            t!("er.workspace.cancel").to_string()
                        })
                        .on_click(move |_, window, cx| {
                            cancel.store(true, Ordering::Relaxed);
                            window.close_dialog(cx);
                        }),
                ),
            )
    }
}

pub fn prompt_and_export_diagram(
    diagram_name: &str,
    diagram_view: Entity<naviduck_ui::diagram::DiagramView>,
    paper_size: Size,
    format: DiagramExportFormat,
    window: &mut Window,
    cx: &mut App,
) {
    let suggested = format!("{}.{}", sanitize_filename(diagram_name), format.extension());
    let dir = naviduck_model::paths::config_dir();
    let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(raw_path))) = rx.await else {
                return;
            };
            let path = ensure_extension(raw_path, format.extension());
            let _ = cx.update(|window, cx| {
                run_export_to_path(&diagram_view, format, path, paper_size, window, cx);
            });
        })
        .detach();
}

pub fn run_export_to_path(
    diagram_view: &Entity<naviduck_ui::diagram::DiagramView>,
    format: DiagramExportFormat,
    path: PathBuf,
    paper_size: Size,
    window: &mut Window,
    cx: &mut App,
) {
    let scene = diagram_view
        .read(cx)
        .to_scene(window, &SceneTheme::export());
    let cancel = Arc::new(AtomicBool::new(false));
    let done_pages = Arc::new(AtomicUsize::new(0));
    let total_pages = Arc::new(AtomicUsize::new(1));
    let target_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("diagram")
        .to_string();

    let progress_view = cx.new(|_| ExportProgressView {
        format,
        target_name,
        cancel: cancel.clone(),
        done_pages: done_pages.clone(),
        total_pages: total_pages.clone(),
        error: None,
    });
    let pv_for_dialog = progress_view.clone();
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .w(tokens::model::EXPORT_PROGRESS_WIDTH.to_pixels(window.rem_size()))
            .title(t!("er.diagram.export_dialog_title", format = format.label()).to_string())
            .close_button(false)
            .keyboard(false)
            .child(pv_for_dialog.clone())
    });

    let cancel_bg = cancel.clone();
    let done_bg = done_pages.clone();
    let total_bg = total_pages.clone();
    let path_bg = path.clone();
    let task = cx.background_executor().spawn(async move {
        let bytes = format.encode(&scene, paper_size, &cancel_bg, &done_bg, &total_bg)?;
        write_atomic_export(&path_bg, &bytes, &cancel_bg)
    });

    let pv_poll = progress_view.clone();
    window
        .spawn(cx, async move |cx| {
            let res = task.await;
            let _ = cx.update(|window, cx| {
                if cancel.load(Ordering::Relaxed) {
                    window.close_dialog(cx);
                    window.push_notification(t!("er.diagram.export_canceled").to_string(), cx);
                    return;
                }
                match res {
                    Ok(()) => {
                        window.close_dialog(cx);
                        window.push_notification(
                            t!("er.diagram.export_done", path = path.display().to_string())
                                .to_string(),
                            cx,
                        );
                    }
                    Err(err) => {
                        pv_poll.update(cx, |v, cx| {
                            v.error = Some(t!("er.diagram.export_failed", error = err).to_string());
                            cx.notify();
                        });
                    }
                }
            });
        })
        .detach();
}

pub fn print_diagram(
    diagram_view: &Entity<naviduck_ui::diagram::DiagramView>,
    paper_size: Size,
    window: &mut Window,
    cx: &mut App,
) {
    if !cfg!(target_os = "macos") && !cx.has_global::<DiagramPrintHook>() {
        return;
    }
    let scene = diagram_view
        .read(cx)
        .to_scene(window, &SceneTheme::export());
    let tmp_pdf =
        std::env::temp_dir().join(format!("naviduck-print-{}.pdf", Uuid::new_v4().simple()));
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let total = Arc::new(AtomicUsize::new(1));

    let tmp_bg = tmp_pdf.clone();
    let task = cx.background_executor().spawn(async move {
        let bytes = DiagramExportFormat::Pdf.encode(&scene, paper_size, &cancel, &done, &total)?;
        std::fs::write(&tmp_bg, bytes).map_err(|e| e.to_string())?;
        Ok::<PathBuf, String>(tmp_bg)
    });

    window
        .spawn(cx, async move |cx| {
            let res = task.await;
            let _ = cx.update(|window, cx| match res {
                Ok(pdf_path) => {
                    let hook = cx.try_global::<DiagramPrintHook>().map(|h| h.0.clone());
                    let result = match hook {
                        Some(cb) => cb(pdf_path.clone(), window, cx),
                        None => Err(t!("er.diagram.print_unavailable").to_string()),
                    };
                    let _ = std::fs::remove_file(&pdf_path);
                    if let Err(err) = result {
                        window.push_notification(
                            t!("er.diagram.print_failed", error = err).to_string(),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&tmp_pdf);
                    window.push_notification(
                        t!("er.diagram.print_failed", error = err).to_string(),
                        cx,
                    );
                }
            });
        })
        .detach();
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    if cleaned.is_empty() {
        "diagram".to_string()
    } else {
        cleaned
    }
}
