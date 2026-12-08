//! Declarative `options_schema` form state and renderer shared by plugin-backed transfer formats.

use std::collections::BTreeMap;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div,
};
use naviduck_model::transfer::{FormatOptionKind, FormatOptionSchema};
use naviduck_ui::skin::FormRow;
use naviduck_ui::{palette, tokens};
use rust_i18n::t;

/// Holds UI control entities and primitive values backing a plugin format's `options_schema`.
#[derive(Default)]
pub(crate) struct CustomOptionsState {
    values: BTreeMap<String, serde_json::Value>,
    inputs: BTreeMap<String, Entity<InputState>>,
    selects: BTreeMap<String, Entity<SelectState<Vec<SharedString>>>>,
}

impl CustomOptionsState {
    pub fn sync(&mut self, schema: &[FormatOptionSchema], window: &mut Window, cx: &mut App) {
        self.values.clear();
        self.inputs.clear();
        self.selects.clear();

        for opt in schema {
            match opt.kind {
                FormatOptionKind::Checkbox => {
                    let v = opt
                        .default
                        .as_ref()
                        .and_then(|d| d.as_bool())
                        .unwrap_or(false);
                    self.values
                        .insert(opt.key.clone(), serde_json::Value::Bool(v));
                }
                FormatOptionKind::Select => {
                    let initial = opt
                        .default
                        .as_ref()
                        .and_then(|d| d.as_str())
                        .and_then(|s| opt.choices.iter().position(|c| c == s))
                        .unwrap_or(0);
                    let labels: Vec<SharedString> = opt
                        .choices
                        .iter()
                        .cloned()
                        .map(SharedString::from)
                        .collect();
                    let sel = (!labels.is_empty()).then(|| IndexPath::default().row(initial));
                    let entity = cx.new(|cx| SelectState::new(labels, sel, window, cx));
                    self.selects.insert(opt.key.clone(), entity);
                }
                FormatOptionKind::Text | FormatOptionKind::Number => {
                    let default_str = match &opt.default {
                        Some(serde_json::Value::String(s)) => s.clone(),
                        Some(serde_json::Value::Number(n)) => n.to_string(),
                        Some(serde_json::Value::Bool(b)) => b.to_string(),
                        _ => String::new(),
                    };
                    let entity =
                        cx.new(|cx| InputState::new(window, cx).default_value(default_str));
                    self.inputs.insert(opt.key.clone(), entity);
                }
            }
        }
    }

    pub fn set_bool(&mut self, key: &str, checked: bool) {
        self.values
            .insert(key.to_owned(), serde_json::Value::Bool(checked));
    }

    pub fn bool_value(&self, key: &str) -> bool {
        self.values
            .get(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    pub fn apply_json(
        &mut self,
        raw: &str,
        schema: &[FormatOptionSchema],
        window: &mut Window,
        cx: &mut App,
    ) {
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw)
        else {
            return;
        };
        for opt in schema {
            let Some(val) = map.get(&opt.key) else {
                continue;
            };
            match opt.kind {
                FormatOptionKind::Checkbox => {
                    if let Some(b) = val.as_bool() {
                        self.values
                            .insert(opt.key.clone(), serde_json::Value::Bool(b));
                    }
                }
                FormatOptionKind::Select => {
                    if let Some(choice) = val.as_str()
                        && let Some(idx) = opt.choices.iter().position(|c| c == choice)
                        && let Some(entity) = self.selects.get(&opt.key)
                    {
                        entity.update(cx, |sel, cx| {
                            sel.set_selected_index(Some(IndexPath::default().row(idx)), window, cx);
                        });
                    }
                }
                FormatOptionKind::Text | FormatOptionKind::Number => {
                    let s = match val {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Number(n) => n.to_string(),
                        other => other.to_string(),
                    };
                    if let Some(entity) = self.inputs.get(&opt.key) {
                        entity.update(cx, |inp, cx| inp.set_value(s, window, cx));
                    }
                }
            }
        }
    }

    pub fn to_json_string(&self, schema: &[FormatOptionSchema], cx: &App) -> String {
        let mut out = serde_json::Map::new();
        for opt in schema {
            match opt.kind {
                FormatOptionKind::Checkbox => {
                    out.insert(
                        opt.key.clone(),
                        serde_json::Value::Bool(self.bool_value(&opt.key)),
                    );
                }
                FormatOptionKind::Select => {
                    let choice = self
                        .selects
                        .get(&opt.key)
                        .and_then(|sel| sel.read(cx).selected_index(cx))
                        .and_then(|idx| opt.choices.get(idx.row))
                        .cloned()
                        .or_else(|| opt.choices.first().cloned())
                        .unwrap_or_default();
                    out.insert(opt.key.clone(), serde_json::Value::String(choice));
                }
                FormatOptionKind::Text => {
                    let val = self
                        .inputs
                        .get(&opt.key)
                        .map(|inp| inp.read(cx).value().to_string())
                        .unwrap_or_default();
                    out.insert(opt.key.clone(), serde_json::Value::String(val));
                }
                FormatOptionKind::Number => {
                    let raw = self
                        .inputs
                        .get(&opt.key)
                        .map(|inp| inp.read(cx).value().trim().to_string())
                        .unwrap_or_default();
                    let json_val = if let Ok(i) = raw.parse::<i64>() {
                        serde_json::Value::Number(i.into())
                    } else if let Ok(f) = raw.parse::<f64>()
                        && let Some(n) = serde_json::Number::from_f64(f)
                    {
                        serde_json::Value::Number(n)
                    } else {
                        serde_json::Value::String(raw)
                    };
                    out.insert(opt.key.clone(), json_val);
                }
            }
        }
        serde_json::Value::Object(out).to_string()
    }
}

pub(crate) fn render_custom_options<V: 'static>(
    id_prefix: &str,
    state: &CustomOptionsState,
    schema: &[FormatOptionSchema],
    busy: bool,
    on_bool: impl Fn(&mut V, &str, bool, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    if schema.is_empty() {
        return None;
    }
    let p = palette(cx);
    let mut rows = v_flex().w_full().min_w_0().gap_2().child(
        div()
            .text_size(tokens::font::SIZE_SMALL.rems())
            .text_color(p.label_secondary)
            .child(t!("transfer.wizard.plugin_options").to_string()),
    );

    for (ix, opt) in schema.iter().enumerate() {
        let label = resolve_option_title(opt);
        let key = opt.key.clone();
        match opt.kind {
            FormatOptionKind::Checkbox => {
                let checked = state.bool_value(&opt.key);
                rows = rows.child(
                    h_flex().w_full().min_w_0().child(
                        Checkbox::new((SharedString::from(format!("{id_prefix}-chk")), ix))
                            .label(label)
                            .checked(checked)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, val: &bool, _, cx| {
                                on_bool(this, &key, *val, cx);
                            })),
                    ),
                );
            }
            FormatOptionKind::Select => {
                if let Some(sel) = state.selects.get(&opt.key) {
                    rows = rows.child(
                        FormRow::new(label, Select::new(sel).small().disabled(busy)).hug_label(),
                    );
                }
            }
            FormatOptionKind::Text | FormatOptionKind::Number => {
                if let Some(inp) = state.inputs.get(&opt.key) {
                    rows = rows.child(
                        FormRow::new(label, Input::new(inp).small().disabled(busy)).hug_label(),
                    );
                }
            }
        }
    }

    Some(rows.into_any_element())
}

fn resolve_option_title(opt: &FormatOptionSchema) -> String {
    let locale = rust_i18n::locale();
    let loc_str: &str = &locale;
    if let Some(exact) = opt.titles.get(loc_str) {
        return exact.clone();
    }
    if let Some((prefix, _)) = loc_str.split_once('-')
        && let Some(lang) = opt.titles.get(prefix)
    {
        return lang.clone();
    }
    opt.title
        .clone()
        .or_else(|| opt.titles.get("en").cloned())
        .unwrap_or_else(|| opt.key.clone())
}
