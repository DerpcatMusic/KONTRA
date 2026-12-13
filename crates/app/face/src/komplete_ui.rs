//! Kontakt 8 Komplete UI (`.kscript` / JSON declarative view) parser and
//! [`kontra_ui_model::Interface`] widget builder.
//!
//! Supports both Kontakt 8 `.kscript` declarative tree syntax (`View { Row { Knob { ... } } }`)
//! and structured JSON view manifests, laying out nested `Row`/`Column`/`Grid`/`Stack`/`Panel`
//! containers into real interactive [`kontra_ui_model::Widget`] trees bound to script
//! variables, KSP control IDs, or MIDI CC parameters.

use std::collections::HashMap;
use std::fmt;

use kontra_ui_model as ui;

/// Errors returned when parsing or compiling a Komplete UI `.kscript` / JSON manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KompleteUiError {
    EmptyInput,
    Syntax { offset: usize, message: String },
    Json(String),
    InvalidTree(String),
}

impl fmt::Display for KompleteUiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "Komplete UI document is empty"),
            Self::Syntax { offset, message } => {
                write!(f, "Komplete UI syntax error at byte {offset}: {message}")
            }
            Self::Json(msg) => write!(f, "Komplete UI JSON error: {msg}"),
            Self::InvalidTree(msg) => write!(f, "Komplete UI tree validation error: {msg}"),
        }
    }
}

impl std::error::Error for KompleteUiError {}

/// A declarative property value in a `.kscript` or JSON Komplete UI node.
#[derive(Clone, Debug, PartialEq)]
pub enum KuiValue {
    Bool(bool),
    Number(f64),
    String(String),
    List(Vec<KuiValue>),
}

impl KuiValue {
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) if n.is_finite() => Some(*n),
            Self::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Number(_) | Self::List(_) => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Number(n) => Some(*n != 0.0),
            Self::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Some(true),
                "false" | "0" | "no" | "off" => Some(false),
                _ => None,
            },
            Self::List(_) => None,
        }
    }
}

/// Parsed declarative node in a Komplete UI tree.
#[derive(Clone, Debug, PartialEq)]
pub struct KuiNode {
    pub kind: String,
    pub props: HashMap<String, KuiValue>,
    pub children: Vec<KuiNode>,
}

impl KuiNode {
    fn prop_f64(&self, key: &str) -> Option<f64> {
        self.props.get(key).and_then(KuiValue::as_f64)
    }

    fn prop_str(&self, key: &str) -> Option<&str> {
        self.props.get(key).and_then(KuiValue::as_str)
    }

    fn prop_bool(&self, key: &str) -> Option<bool> {
        self.props.get(key).and_then(KuiValue::as_bool)
    }

    fn prop_string_list(&self, key: &str) -> Vec<String> {
        match self.props.get(key) {
            Some(KuiValue::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    KuiValue::String(s) => Some(s.clone()),
                    KuiValue::Number(n) => Some(format!("{n}")),
                    KuiValue::Bool(b) => Some(b.to_string()),
                    KuiValue::List(_) => None,
                })
                .collect(),
            Some(KuiValue::String(s)) => s
                .split(['|', ','])
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Parses either a JSON Komplete UI manifest or a `.kscript` declarative view document.
pub fn parse_komplete_ui(source: &str) -> Result<KuiNode, KompleteUiError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(KompleteUiError::EmptyInput);
    }
    if trimmed.starts_with('{') {
        parse_json_ui(trimmed)
    } else {
        let mut p = KscriptParser::new(source);
        let root = p.parse_node()?;
        Ok(root)
    }
}

const MAX_PARSE_DEPTH: usize = 64;

fn parse_json_ui(source: &str) -> Result<KuiNode, KompleteUiError> {
    let val: serde_json::Value =
        serde_json::from_str(source).map_err(|e| KompleteUiError::Json(e.to_string()))?;
    let root_val = val.get("view").unwrap_or(&val);
    json_to_node(root_val, "View", 0)
}

fn json_to_node(
    val: &serde_json::Value,
    default_kind: &str,
    depth: usize,
) -> Result<KuiNode, KompleteUiError> {
    if depth >= MAX_PARSE_DEPTH {
        return Err(KompleteUiError::Json(
            "Komplete UI nesting exceeds maximum depth".into(),
        ));
    }
    let obj = val
        .as_object()
        .ok_or_else(|| KompleteUiError::Json("Komplete UI node must be a JSON object".into()))?;
    let kind = obj
        .get("type")
        .or_else(|| obj.get("kind"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(default_kind)
        .to_owned();
    let mut props = HashMap::new();
    let mut children = Vec::new();
    for (k, v) in obj {
        if k == "type" || k == "kind" {
            continue;
        }
        if k == "children" || k == "widgets" || k == "items_nodes" {
            if let Some(arr) = v.as_array() {
                for child in arr {
                    children.push(json_to_node(child, "Panel", depth + 1)?);
                }
            }
            continue;
        }
        if let Some(kv) = json_to_value(v, depth + 1) {
            props.insert(k.to_ascii_lowercase(), kv);
        }
    }
    Ok(KuiNode {
        kind,
        props,
        children,
    })
}

fn json_to_value(v: &serde_json::Value, depth: usize) -> Option<KuiValue> {
    if depth >= MAX_PARSE_DEPTH {
        return None;
    }
    match v {
        serde_json::Value::Bool(b) => Some(KuiValue::Bool(*b)),
        serde_json::Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map(KuiValue::Number),
        serde_json::Value::String(s) => Some(KuiValue::String(s.clone())),
        serde_json::Value::Array(arr) => Some(KuiValue::List(
            arr.iter()
                .filter_map(|item| json_to_value(item, depth + 1))
                .collect(),
        )),
        _ => None,
    }
}

struct KscriptParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> KscriptParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        }
    }

    fn err(&self, msg: impl Into<String>) -> KompleteUiError {
        KompleteUiError::Syntax {
            offset: self.pos,
            message: msg.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws_and_comments(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() || b == b',' || b == b';' {
                self.pos += 1;
            } else if b == b'/' && self.bytes.get(self.pos + 1) == Some(&b'/') {
                self.pos += 2;
                while let Some(c) = self.peek() {
                    self.pos += 1;
                    if c == b'\n' {
                        break;
                    }
                }
            } else if b == b'/' && self.bytes.get(self.pos + 1) == Some(&b'*') {
                self.pos += 2;
                let mut closed = false;
                while self.pos + 1 < self.bytes.len() {
                    if self.bytes.get(self.pos) == Some(&b'*')
                        && self.bytes.get(self.pos + 1) == Some(&b'/')
                    {
                        self.pos += 2;
                        closed = true;
                        break;
                    }
                    self.pos += 1;
                }
                if !closed {
                    self.pos = self.bytes.len();
                }
            } else {
                break;
            }
        }
    }

    fn parse_ident(&mut self) -> Result<String, KompleteUiError> {
        self.skip_ws_and_comments();
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'$' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("expected identifier"));
        }
        Ok(self.src.get(start..self.pos).unwrap_or("").to_owned())
    }

    fn parse_string(&mut self) -> Result<String, KompleteUiError> {
        let quote = self.peek().ok_or_else(|| self.err("expected string"))?;
        if quote != b'"' && quote != b'\'' {
            return Err(self.err("expected quoted string"));
        }
        self.pos += 1;
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while let Some(b) = self.peek() {
            if b == quote {
                if let Some(seg) = self.src.get(chunk_start..self.pos) {
                    out.push_str(seg);
                }
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                if let Some(seg) = self.src.get(chunk_start..self.pos) {
                    out.push_str(seg);
                }
                self.pos += 1;
                if let Some(esc) = self.peek() {
                    self.pos += 1;
                    match esc {
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        b'\\' => out.push('\\'),
                        b'"' => out.push('"'),
                        b'\'' => out.push('\''),
                        other => out.push(other as char),
                    }
                    chunk_start = self.pos;
                } else {
                    return Err(self.err("unterminated escape sequence"));
                }
            } else {
                self.pos += 1;
            }
        }
        Err(self.err("unterminated string literal"))
    }

    fn parse_value(&mut self) -> Result<KuiValue, KompleteUiError> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(self.err("Komplete UI nesting exceeds maximum depth"));
        }
        self.skip_ws_and_comments();
        match self.peek() {
            Some(b'"' | b'\'') => Ok(KuiValue::String(self.parse_string()?)),
            Some(b'[') => {
                self.pos += 1;
                self.depth += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws_and_comments();
                    match self.peek() {
                        None => {
                            self.depth -= 1;
                            return Err(self.err("unterminated '[' list"));
                        }
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        Some(_) => match self.parse_value() {
                            Ok(v) => items.push(v),
                            Err(e) => {
                                self.depth -= 1;
                                return Err(e);
                            }
                        },
                    }
                }
                self.depth -= 1;
                Ok(KuiValue::List(items))
            }
            Some(b'#') => {
                // Hex color literal like #112233
                let start = self.pos;
                self.pos += 1;
                while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                    self.pos += 1;
                }
                Ok(KuiValue::String(
                    self.src.get(start..self.pos).unwrap_or("").to_owned(),
                ))
            }
            Some(_) => {
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b.is_ascii_whitespace()
                        || matches!(b, b',' | b';' | b'}' | b']' | b'{' | b':')
                    {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(self.err("unexpected token while parsing value"));
                }
                let tok = self.src.get(start..self.pos).unwrap_or("");
                if tok.eq_ignore_ascii_case("true") {
                    Ok(KuiValue::Bool(true))
                } else if tok.eq_ignore_ascii_case("false") {
                    Ok(KuiValue::Bool(false))
                } else if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X"))
                    && let Ok(n) = u32::from_str_radix(hex, 16)
                {
                    Ok(KuiValue::Number(f64::from(n)))
                } else if let Ok(n) = tok.parse::<f64>()
                    && n.is_finite()
                {
                    Ok(KuiValue::Number(n))
                } else {
                    Ok(KuiValue::String(tok.to_owned()))
                }
            }
            None => Err(self.err("unexpected end of input while parsing value")),
        }
    }

    fn parse_node(&mut self) -> Result<KuiNode, KompleteUiError> {
        if self.depth >= MAX_PARSE_DEPTH {
            return Err(self.err("Komplete UI nesting exceeds maximum depth"));
        }
        self.depth += 1;
        let res = self.parse_node_inner();
        self.depth -= 1;
        res
    }

    fn parse_node_inner(&mut self) -> Result<KuiNode, KompleteUiError> {
        self.skip_ws_and_comments();
        // Skip optional top-level `export default` / `view` / `component` preamble keywords
        let mut kind = self.parse_ident()?;
        self.skip_ws_and_comments();
        if (kind.eq_ignore_ascii_case("export")
            || kind.eq_ignore_ascii_case("default")
            || kind.eq_ignore_ascii_case("component"))
            && self.peek() != Some(b'{')
        {
            kind = self.parse_ident()?;
            self.skip_ws_and_comments();
        }
        // Optional node name token before `{`, e.g. `View Main { ... }`
        let mut props = HashMap::new();
        if self.peek() != Some(b'{') {
            if matches!(self.peek(), Some(b'"' | b'\'')) {
                let title = self.parse_string()?;
                props.insert("id".to_owned(), KuiValue::String(title));
            } else {
                let tag = self.parse_ident()?;
                props.insert("id".to_owned(), KuiValue::String(tag));
            }
            self.skip_ws_and_comments();
        }
        if self.peek() != Some(b'{') {
            return Err(self.err(format!("expected '{{' after node `{kind}`")));
        }
        self.pos += 1;
        let mut children = Vec::new();
        loop {
            self.skip_ws_and_comments();
            match self.peek() {
                None => return Err(self.err("unterminated '{' block")),
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(_) => {
                    let save = self.pos;
                    let key = self.parse_ident()?;
                    self.skip_ws_and_comments();
                    if matches!(self.peek(), Some(b':' | b'=')) {
                        self.pos += 1;
                        let val = self.parse_value()?;
                        props.insert(key.to_ascii_lowercase(), val);
                    } else {
                        self.pos = save;
                        children.push(self.parse_node()?);
                    }
                }
            }
        }
        Ok(KuiNode {
            kind,
            props,
            children,
        })
    }
}

/// Builds a live, validated [`kontra_ui_model::Interface`] from a `.kscript` or JSON
/// Komplete UI document, resolving `$var` parameter bindings against `control_ids`.
pub fn build_komplete_ui(
    source: &str,
    slot: u8,
    control_ids: &[(String, i32)],
) -> Result<ui::Interface, KompleteUiError> {
    let root = parse_komplete_ui(source)?;
    let title = root
        .prop_str("title")
        .or_else(|| root.prop_str("name"))
        .or_else(|| root.prop_str("id"))
        .unwrap_or("Komplete UI")
        .to_owned();
    let width = root.prop_f64("width").unwrap_or(800.0).max(1.0);
    let height = root.prop_f64("height").unwrap_or(450.0).max(1.0);
    let bg_color = root
        .prop_str("background")
        .or_else(|| root.prop_str("bg_color"))
        .and_then(parse_color)
        .or_else(|| root.prop_f64("bg_color").map(|n| ui::Rgba::rgb(n as u32)))
        .or(Some(ui::Rgba::rgb(0x1e_20_24)));

    let mut tree = ui::Interface {
        source: ui::Source::Ksp { slot },
        performance: true,
        z_order: ui::ZOrder::Global,
        picture_sizing: ui::PictureSizing::IntrinsicWhenUnstretched,
        stock_skin: ui::StockSkin::Kontakt,
        text_policy: ui::TextPolicy::KONTAKT,
        table_style: ui::TableStyle::KONTAKT,
        pages: vec![ui::Page {
            name: title.clone(),
            size: ui::Size { width, height },
            height_rows: None,
            background: ui::Background {
                color: bg_color,
                ..ui::Background::default()
            },
        }],
        native_ui: Some(ui::NativeUi { entry: title }),
        ..ui::Interface::default()
    };

    let mut id_map = HashMap::with_capacity(control_ids.len() * 2);
    for (name, id) in control_ids {
        id_map.insert(name.to_ascii_lowercase(), *id);
        let bare = name.trim_start_matches(['$', '%', '@', '~', '?', '!']);
        id_map.insert(bare.to_ascii_lowercase(), *id);
    }

    let mut ctx = EmitCtx {
        tree: &mut tree,
        slot,
        id_map: &id_map,
        auto_id: 0,
    };
    let root_bounds = ui::Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    ctx.emit_children(&root, None, root_bounds);
    tree.validate()
        .map_err(|e| KompleteUiError::InvalidTree(e.to_string()))?;
    Ok(tree)
}

struct EmitCtx<'a> {
    tree: &'a mut ui::Interface,
    slot: u8,
    id_map: &'a HashMap<String, i32>,
    auto_id: usize,
}

impl EmitCtx<'_> {
    fn next_name(&mut self, prefix: &str) -> String {
        self.auto_id += 1;
        format!("{prefix}_{}", self.auto_id)
    }

    fn emit_children(
        &mut self,
        container: &KuiNode,
        parent: Option<ui::WidgetRef>,
        bounds: ui::Rect,
    ) {
        let kind_lc = container.kind.to_ascii_lowercase();
        let padding = container.prop_f64("padding").unwrap_or(8.0).max(0.0);
        let spacing = container.prop_f64("spacing").unwrap_or(8.0).max(0.0);
        let inner_w = (bounds.width - 2.0 * padding).max(1.0);
        let inner_h = (bounds.height - 2.0 * padding).max(1.0);

        let mut cursor_x = padding;
        let mut cursor_y = padding;
        let cols = container
            .prop_f64("columns")
            .map_or(4usize, |c| (c as usize).max(1));

        for (idx, child) in container.children.iter().enumerate() {
            let (def_w, def_h) = default_size(&child.kind);
            let w = child.prop_f64("width").unwrap_or(def_w).max(1.0);
            let h = child.prop_f64("height").unwrap_or(def_h).max(1.0);
            let (x, y) = if let (Some(ex), Some(ey)) = (child.prop_f64("x"), child.prop_f64("y")) {
                (ex, ey)
            } else {
                match kind_lc.as_str() {
                    "row" | "hstack" => {
                        let pos = (cursor_x, cursor_y);
                        cursor_x += w + spacing;
                        pos
                    }
                    "grid" => {
                        let col = idx % cols;
                        let row = idx / cols;
                        let cell_w = ((inner_w - spacing * (cols.saturating_sub(1) as f64))
                            / cols as f64)
                            .max(w);
                        (
                            padding + col as f64 * (cell_w + spacing),
                            padding + row as f64 * (h + spacing),
                        )
                    }
                    "stack" | "zstack" => (padding, padding),
                    _ => {
                        // View / Column / VStack / Panel default vertical flow
                        let pos = (cursor_x, cursor_y);
                        cursor_y += h + spacing;
                        pos
                    }
                }
            };
            let rect = ui::Rect {
                x,
                y,
                width: w.min(inner_w.max(w)),
                height: h.min(inner_h.max(h)),
            };
            self.emit_node(child, parent, rect);
        }
    }

    fn emit_node(&mut self, node: &KuiNode, parent: Option<ui::WidgetRef>, rect: ui::Rect) {
        let kind_lc = node.kind.to_ascii_lowercase();
        let name = node
            .prop_str("id")
            .or_else(|| node.prop_str("name"))
            .map(str::to_owned)
            .unwrap_or_else(|| self.next_name(&kind_lc));
        let label_text = node
            .prop_str("label")
            .or_else(|| node.prop_str("text"))
            .unwrap_or(&name)
            .to_owned();

        let is_container = matches!(
            kind_lc.as_str(),
            "view" | "panel" | "row" | "hstack" | "column" | "vstack" | "grid" | "stack" | "zstack"
        );
        if is_container {
            let mut w = ui::Widget::new(name, ui::PageRef(0), rect, ui::Kind::Panel);
            w.parent = parent;
            w.text = node.prop_str("title").unwrap_or("").to_owned();
            w.hidden = node.prop_bool("hidden").unwrap_or(false);
            if let Some(c) = node
                .prop_str("background")
                .or_else(|| node.prop_str("bg_color"))
                .and_then(parse_color)
            {
                w.colors.background = Some(c);
            }
            let panel_ref = ui::WidgetRef(self.tree.widgets.len());
            self.tree.widgets.push(w);
            self.emit_children(
                node,
                Some(panel_ref),
                ui::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: rect.width,
                    height: rect.height,
                },
            );
            return;
        }

        let min = node.prop_f64("min").unwrap_or(0.0);
        let max = node.prop_f64("max").unwrap_or(100.0).max(min);
        let default = node.prop_f64("default").unwrap_or(min).clamp(min, max);
        let value_num = node.prop_f64("value").unwrap_or(default).clamp(min, max);
        let step = node.prop_f64("step").filter(|&s| s > 0.0);
        let unit = node.prop_str("unit").unwrap_or("").to_owned();
        let ratio = node.prop_f64("ratio").unwrap_or(1.0);
        let range = ui::Range {
            min,
            max,
            default,
            step,
        };
        let display = ui::Display {
            ratio,
            unit,
            format: ui::ValueFormat::FixedPrecision,
        };

        let (kind, initial_val) = match kind_lc.as_str() {
            "knob" | "dial" => (
                ui::Kind::Knob { range, display },
                Some(ui::Value::Real(value_num)),
            ),
            "slider" | "fader" => {
                let orientation = match node.prop_str("orientation") {
                    Some(o) if o.eq_ignore_ascii_case("horizontal") => ui::Orientation::Horizontal,
                    _ => {
                        if rect.width > rect.height {
                            ui::Orientation::Horizontal
                        } else {
                            ui::Orientation::Vertical
                        }
                    }
                };
                (
                    ui::Kind::Slider { range, orientation },
                    Some(ui::Value::Real(value_num)),
                )
            }
            "button" => (
                ui::Kind::Button {
                    momentary: node.prop_bool("momentary").unwrap_or(false),
                },
                Some(ui::Value::Integer(i32::from(value_num != 0.0))),
            ),
            "switch" | "toggle" => (
                ui::Kind::Switch,
                Some(ui::Value::Integer(i32::from(value_num != 0.0))),
            ),
            "menu" | "dropdown" | "select" => {
                let items = node
                    .prop_string_list("items")
                    .into_iter()
                    .enumerate()
                    .map(|(i, text)| ui::MenuItem {
                        text,
                        value: i as i32,
                        visible: true,
                    })
                    .collect();
                (
                    ui::Kind::Menu { items },
                    Some(ui::Value::Integer(value_num.round() as i32)),
                )
            }
            "valueedit" | "number" | "spinbox" => (
                ui::Kind::ValueEdit {
                    range,
                    display,
                    arrows: node.prop_bool("arrows").unwrap_or(true),
                },
                Some(ui::Value::Real(value_num)),
            ),
            "image" | "picture" => (ui::Kind::Image, None),
            _ => (ui::Kind::Label, None),
        };

        let mut w = ui::Widget::new(name.clone(), ui::PageRef(0), rect, kind);
        w.parent = parent;
        w.text = label_text;
        w.value = initial_val;
        w.initial_value = value_num;
        w.hidden = node.prop_bool("hidden").unwrap_or(false);
        w.enabled = node.prop_bool("enabled").unwrap_or(true);
        if let Some(tip) = node.prop_str("tooltip").or_else(|| node.prop_str("help")) {
            w.tooltip = tip.to_owned();
        }
        if let Some(bg) = node
            .prop_str("background")
            .or_else(|| node.prop_str("bg_color"))
            .and_then(parse_color)
        {
            w.colors.background = Some(bg);
        }

        // Resolve parameter binding (`bind: "$cutoff"`, `bind: "cc:74"`, or matching control name).
        if let Some(bind) = node.prop_str("bind").or_else(|| node.prop_str("param")) {
            if let Some(cc_str) = bind
                .strip_prefix("cc:")
                .or_else(|| bind.strip_prefix("CC:"))
                && let Ok(cc) = cc_str.trim().parse::<u8>()
            {
                w.binding = ui::Binding::Cc { cc: cc.min(127) };
            } else {
                let var_name = bind.trim();
                w.binding = ui::Binding::Variable {
                    script: self.slot,
                    name: var_name.to_owned(),
                };
                if let Some(&cid) = self.id_map.get(&var_name.to_ascii_lowercase()).or_else(|| {
                    self.id_map.get(
                        &var_name
                            .trim_start_matches(['$', '%', '@', '~', '?', '!'])
                            .to_ascii_lowercase(),
                    )
                }) {
                    w.source_id = Some(cid);
                }
                w.automation.name = Some(var_name.trim_start_matches('$').to_owned());
                w.automation.allowed = true;
            }
        } else if let Some(&cid) = self.id_map.get(&name.to_ascii_lowercase()) {
            w.source_id = Some(cid);
            w.binding = ui::Binding::Variable {
                script: self.slot,
                name: format!("${name}"),
            };
        }

        self.tree.widgets.push(w);
    }
}

fn default_size(kind: &str) -> (f64, f64) {
    match kind.to_ascii_lowercase().as_str() {
        "knob" | "dial" => (72.0, 72.0),
        "slider" | "fader" => (160.0, 28.0),
        "button" | "switch" | "toggle" => (96.0, 32.0),
        "menu" | "dropdown" | "select" => (140.0, 28.0),
        "label" => (140.0, 24.0),
        "valueedit" | "number" | "spinbox" => (88.0, 26.0),
        "row" | "hstack" => (760.0, 96.0),
        "column" | "vstack" => (240.0, 320.0),
        "grid" => (760.0, 220.0),
        "panel" | "stack" | "zstack" | "view" => (320.0, 180.0),
        _ => (100.0, 32.0),
    }
}

fn parse_color(s: &str) -> Option<ui::Rgba> {
    let hex = s
        .trim()
        .strip_prefix('#')
        .or_else(|| s.trim().strip_prefix("0x"))
        .or_else(|| s.trim().strip_prefix("0X"))?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    if hex.len() == 8 {
        Some(ui::Rgba {
            r: ((v >> 16) & 0xFF) as u8,
            g: ((v >> 8) & 0xFF) as u8,
            b: (v & 0xFF) as u8,
            a: ((v >> 24) & 0xFF) as u8,
        })
    } else {
        Some(ui::Rgba::rgb(v & 0xFF_FFFF))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kscript_dsl_into_validated_ui_model() {
        let kscript = r#"
            // Komplete UI declarative script
            View {
                title: "Synth Main"
                width: 640
                height: 360
                Row {
                    id: "controls"
                    spacing: 12
                    Knob {
                        id: "cutoff"
                        label: "Cutoff"
                        min: 20
                        max: 20000
                        default: 1200
                        value: 1500
                        unit: "Hz"
                        bind: "$cutoff"
                    }
                    Toggle {
                        id: "bypass"
                        label: "Bypass"
                        value: 1
                        bind: "$bypass"
                    }
                    Menu {
                        id: "mode"
                        label: "Filter Mode"
                        items: ["LP24", "BP12", "HP12"]
                        value: 1
                        bind: "$mode"
                    }
                }
            }
        "#;
        let tree = build_komplete_ui(
            kscript,
            0,
            &[
                ("$cutoff".into(), 1000),
                ("$bypass".into(), 1001),
                ("$mode".into(), 1002),
            ],
        )
        .unwrap();
        assert_eq!(tree.pages[0].name, "Synth Main");
        assert_eq!(tree.pages[0].size.width, 640.0);
        let cutoff = tree.widgets.iter().find(|w| w.name == "cutoff").unwrap();
        assert_eq!(cutoff.source_id, Some(1000));
        assert!(matches!(cutoff.kind, ui::Kind::Knob { .. }));
        assert_eq!(cutoff.value, Some(ui::Value::Real(1500.0)));
        assert!(matches!(
            cutoff.binding,
            ui::Binding::Variable { script: 0, ref name } if name == "$cutoff"
        ));
        let mode = tree.widgets.iter().find(|w| w.name == "mode").unwrap();
        assert!(matches!(&mode.kind, ui::Kind::Menu { items } if items.len() == 3));
    }

    #[test]
    fn parse_json_manifest_into_validated_ui_model() {
        let json = r#"{
            "title": "JSON View",
            "width": 500,
            "height": 280,
            "children": [
                {
                    "type": "Slider",
                    "id": "mix",
                    "label": "Dry/Wet",
                    "min": 0,
                    "max": 100,
                    "value": 45,
                    "bind": "cc:74"
                }
            ]
        }"#;
        let tree = build_komplete_ui(json, 0, &[]).unwrap();
        assert_eq!(tree.pages[0].name, "JSON View");
        let mix = tree.widgets.iter().find(|w| w.name == "mix").unwrap();
        assert!(matches!(mix.kind, ui::Kind::Slider { .. }));
        assert_eq!(mix.binding, ui::Binding::Cc { cc: 74 });
    }
}
