use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use base64::Engine as _;
use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Image, ImageFormat, ImageSource, Resource, Result, SharedString};

pub const PLUGIN_ASSET_PREFIX: &str = "plugin-asset://";

/// Decodes a base64-encoded raster image (`image/png`, `image/jpeg`, `image/bmp`, `image/svg+xml`)
/// into a GPUI [`Image`] for preview rendering.
pub fn decode_base64_image(mime: &str, data_base64: &str) -> Option<Arc<Image>> {
    let fmt = match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/bmp" => ImageFormat::Bmp,
        "image/svg+xml" => ImageFormat::Svg,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.trim())
        .ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

/// Wraps a `NaviduckAssets` path or `plugin-asset://` key so GPUI loads it via
/// `AssetSource::load` instead of treating custom schemes as network URIs.
pub fn embedded_image(path: impl Into<SharedString>) -> ImageSource {
    ImageSource::Resource(Resource::Embedded(path.into()))
}

static PLUGIN_ASSETS: OnceLock<RwLock<HashMap<String, Vec<u8>>>> = OnceLock::new();

fn plugin_assets_store() -> &'static RwLock<HashMap<String, Vec<u8>>> {
    PLUGIN_ASSETS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Normalizes a safe relative asset path inside a plugin directory into a `plugin-asset://` URI.
pub fn plugin_asset_uri(plugin_id: &str, rel_path: &str) -> Option<String> {
    if plugin_id.is_empty()
        || plugin_id.contains('/')
        || plugin_id.contains('\\')
        || plugin_id.contains("..")
    {
        return None;
    }
    let normalized = rel_path.trim().replace('\\', "/");
    let stripped = normalized.trim_start_matches("./");
    if stripped.is_empty() || stripped.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in stripped.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!(
        "{PLUGIN_ASSET_PREFIX}{plugin_id}/{}",
        parts.join("/")
    ))
}

/// Registers validated plugin asset bytes under `plugin-asset://<plugin_id>/<rel_path>`.
pub fn register_plugin_asset(plugin_id: &str, rel_path: &str, bytes: Vec<u8>) -> Option<String> {
    let uri = plugin_asset_uri(plugin_id, rel_path)?;
    if let Ok(mut guard) = plugin_assets_store().write() {
        guard.insert(uri.clone(), bytes);
    }
    Some(uri)
}

/// Removes all registered asset bytes belonging to `plugin_id`.
pub fn unregister_plugin_assets(plugin_id: &str) {
    let prefix = format!("{PLUGIN_ASSET_PREFIX}{plugin_id}/");
    if let Ok(mut guard) = plugin_assets_store().write() {
        guard.retain(|k, _| !k.starts_with(&prefix));
    }
}

// Lucide icons used by the toolbar, navigator and so on that are not among gpui-kit's default 101
icon_assets!(pub ExtraIcons, [
    EyeOff, Scan,
    Plug, SquareTerminal, Table, Eye, SquareFunction, User, Shapes, FileCode,
    DatabaseBackup, CalendarClock, Workflow, ChartPie, Database, Folder, FolderOpen,
    Server, Star, RefreshCw, Layers, Maximize2, Minimize2, CircleCheck, TriangleAlert,
    Plus, Minus, X, Search, Cable, Unplug, Palette, FolderInput, Copy, Trash, Pencil,
    Eraser, Scissors, List, TableProperties, Zap, KeyRound, ListOrdered, CircleX, Info, Code,
    Columns3, Check, RotateCcw, Play, Square, ChevronFirst, ChevronLast, ChevronLeft, ChevronRight,
    Funnel, ArrowUpDown, ArrowUp, ArrowDown, Clipboard, Undo2, Save, FileText, GitCommitHorizontal, CircleStop,
    Hash, Binary, Braces, Key, Blocks, FileClock, Pin, ScrollText, ZoomIn, ZoomOut,
    ListTree, WandSparkles, PanelBottom, PanelRight,
    Download, Upload, FileSpreadsheet, Pause, FileUp, FileDown, SlidersHorizontal, ArrowRight,
    LayoutGrid, Grid3x3, Magnet, Hand, MousePointer, StickyNote, Tag, Image, Lock, LockOpen,
    Group, Ungroup, AlignStartHorizontal, AlignCenterHorizontal, AlignEndHorizontal,
    AlignStartVertical, AlignCenterVertical, AlignEndVertical, FilePlus, BringToFront,
    SendToBack, GitBranch, Sparkles, SquareDashed, Box, Boxes, TextAlignStart, TextAlignCenter, TextAlignEnd,
    Network, ArrowLeftRight, Printer, ExternalLink, BookOpen, FileImage, SquareCheck,
    ArchiveRestore, FileOutput, Mail, Bot, Send, Paperclip, MessageSquare, MessageSquarePlus,
    GitFork, Scale, Ellipsis,
]);

/// Our own color icons, drawn with `img()` (`svg()` can only tint in one color).
const OWN: &[(&str, &[u8])] = &[
    (
        "icons/db/oracle.svg",
        include_bytes!("../assets/icons/db/oracle.svg"),
    ),
    (
        "icons/db/mysql.svg",
        include_bytes!("../assets/icons/db/mysql.svg"),
    ),
    (
        "icons/db/mariadb.svg",
        include_bytes!("../assets/icons/db/mariadb.svg"),
    ),
    (
        "icons/db/postgresql.svg",
        include_bytes!("../assets/icons/db/postgresql.svg"),
    ),
    (
        "icons/db/sqlite.svg",
        include_bytes!("../assets/icons/db/sqlite.svg"),
    ),
    (
        "icons/db/dameng.svg",
        include_bytes!("../assets/icons/db/dameng.svg"),
    ),
    // The official Redis logo (user-supplied, background removed); a raster like the
    // connection icons, not a tinted lucide glyph.
    (
        "icons/db/redis.png",
        include_bytes!("../assets/icons/db/redis.png"),
    ),
    (
        "icons/db/mongodb.svg",
        include_bytes!("../assets/icons/db/mongodb.svg"),
    ),
    (
        "icons/db/mssql.svg",
        include_bytes!("../assets/icons/db/mssql.svg"),
    ),
    (
        "icons/db/plugin.svg",
        include_bytes!("../assets/icons/db/plugin.svg"),
    ),
    (
        "icons/er/line.svg",
        include_bytes!("../assets/icons/er/line.svg"),
    ),
    (
        "icons/er/arrow.svg",
        include_bytes!("../assets/icons/er/arrow.svg"),
    ),
    (
        "icons/er/curve.svg",
        include_bytes!("../assets/icons/er/curve.svg"),
    ),
    (
        "icons/er/polyline-connector.svg",
        include_bytes!("../assets/icons/er/polyline-connector.svg"),
    ),
    (
        "icons/er/curve-connector.svg",
        include_bytes!("../assets/icons/er/curve-connector.svg"),
    ),
    (
        "icons/er/rectangle.svg",
        include_bytes!("../assets/icons/er/rectangle.svg"),
    ),
    (
        "icons/er/ellipse.svg",
        include_bytes!("../assets/icons/er/ellipse.svg"),
    ),
    (
        "icons/er/user.svg",
        include_bytes!("../assets/icons/er/user.svg"),
    ),
    (
        "icons/er/database.svg",
        include_bytes!("../assets/icons/er/database.svg"),
    ),
    (
        "icons/er/cloud.svg",
        include_bytes!("../assets/icons/er/cloud.svg"),
    ),
    (
        "icons/er/trigger.svg",
        include_bytes!("../assets/icons/er/trigger.svg"),
    ),
    (
        "icons/er/server.svg",
        include_bytes!("../assets/icons/er/server.svg"),
    ),
    (
        "icons/er/desktop.svg",
        include_bytes!("../assets/icons/er/desktop.svg"),
    ),
    (
        "icons/er/laptop.svg",
        include_bytes!("../assets/icons/er/laptop.svg"),
    ),
    (
        "icons/er/mobile.svg",
        include_bytes!("../assets/icons/er/mobile.svg"),
    ),
    (
        "icons/er/male.svg",
        include_bytes!("../assets/icons/er/male.svg"),
    ),
    (
        "icons/er/female.svg",
        include_bytes!("../assets/icons/er/female.svg"),
    ),
];

/// App assets: our own icons, then the picked Lucide icons, then gpui-kit's defaults.
/// `Assets` errors on unknown paths, so it must come last.
#[derive(Clone, Copy, Default)]
pub struct NaviduckAssets;

impl AssetSource for NaviduckAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with(PLUGIN_ASSET_PREFIX) {
            if path.contains("..") || path.contains('\\') {
                return Ok(None);
            }
            let bytes = plugin_assets_store()
                .read()
                .ok()
                .and_then(|guard| guard.get(path).cloned());
            return Ok(bytes.map(Cow::Owned));
        }
        if let Some((_, bytes)) = OWN.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items: Vec<SharedString> = OWN
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect();
        if (path.starts_with(PLUGIN_ASSET_PREFIX) || path.is_empty())
            && let Ok(guard) = plugin_assets_store().read()
        {
            items.extend(
                guard
                    .keys()
                    .filter(|k| k.starts_with(path))
                    .map(|k| SharedString::from(k.clone())),
            );
        }
        items.extend(ExtraIcons.list(path)?);
        items.extend(Assets.list(path)?);
        items.sort();
        items.dedup();
        Ok(items)
    }
}

/// An icon by Lucide name (`IconName` only covers the default 101; the rest come from `ExtraIcons`).
pub fn lucide(name: &str) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::default().path(format!("icons/{name}.svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_own_lucide_and_default_icons() {
        let a = NaviduckAssets;
        assert!(a.load("icons/db/sqlite.svg").unwrap().is_some());
        assert!(a.load("icons/plug.svg").unwrap().is_some());
        assert!(a.load("icons/check.svg").unwrap().is_some());
        assert_eq!(a.list("icons/db/").unwrap().len(), 10);
    }

    #[test]
    fn plugin_assets_register_load_and_reject_traversal() {
        assert!(plugin_asset_uri("com.example.drv", "../secret.svg").is_none());
        assert!(plugin_asset_uri("com.example.drv", "/abs/icon.svg").is_none());
        assert!(plugin_asset_uri("com.example.drv", "icons\\..\\secret.svg").is_none());

        let uri = register_plugin_asset(
            "com.example.assets_test",
            "./icons/ch.svg",
            b"<svg/>".to_vec(),
        )
        .expect("valid plugin asset uri");
        assert_eq!(uri, "plugin-asset://com.example.assets_test/icons/ch.svg");
        let a = NaviduckAssets;
        assert_eq!(a.load(&uri).unwrap().as_deref(), Some(b"<svg/>".as_slice()));
        assert!(
            a.load("plugin-asset://com.example.assets_test/../ch.svg")
                .unwrap()
                .is_none()
        );
        unregister_plugin_assets("com.example.assets_test");
        assert!(a.load(&uri).unwrap().is_none());
    }

    /// A missing icon only logs an error and draws nothing, so check every name the sources use.
    // ponytail: finds `lucide("x")` and toolbar `button(id, "x", …)` literals; names built at
    // runtime (kind_icon and the like) are not covered
    #[test]
    fn every_icon_used_in_the_sources_loads() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut names = Vec::new();
        let mut dirs = vec![crates];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.ends_with("target") {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let src = std::fs::read_to_string(&path).unwrap();
                    for part in src.split("lucide(\"").skip(1) {
                        names.push(part.split('"').next().unwrap().to_string());
                    }
                    for part in src.split("button(\"").skip(1) {
                        // The second string argument of button(id, icon, label)
                        let mut fields = part.split('"');
                        if let (Some(_), Some(sep), Some(icon)) =
                            (fields.next(), fields.next(), fields.next())
                            && sep.trim() == ","
                        {
                            names.push(icon.to_string());
                        }
                    }
                }
            }
        }
        names.sort();
        names.dedup();
        assert!(names.len() > 20, "the scan found too few icons: {names:?}");
        let missing: Vec<_> = names
            .iter()
            .filter(|n| {
                NaviduckAssets
                    .load(&format!("icons/{n}.svg"))
                    .ok()
                    .flatten()
                    .is_none()
            })
            .collect();
        assert!(missing.is_empty(), "add these to ExtraIcons: {missing:?}");
    }
}
