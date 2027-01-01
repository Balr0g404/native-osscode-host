//! What extensions draw over the text, for the clients that draw it
//! (docs/EDITOR-PROTOCOL.md, "Decorations"): LSP has nothing for it.

use std::collections::{BTreeMap, HashMap};

use native_osscode_api::decoration::{
    Decoration, DecorationAppearance, DecorationAttachment, DecorationAttachments, DecorationColor,
    DecorationRangeBehavior, DecorationStyle, OverviewRulerLane,
};
use native_osscode_api::workspace::Uri;
use serde_json::{json, Map, Value};

use crate::convert::{markup_json, range_json};

/// Decoration types kept at once, all extensions together. Some create one
/// per color they meet.
const MAX_TYPES: usize = 4_096;
/// Decorated ranges of one document, all types together.
const MAX_RANGES_PER_URI: usize = 50_000;

/// The state a client that comes later is told.
#[derive(Default)]
pub(crate) struct Decorations {
    /// type → its style.
    types: BTreeMap<String, Value>,
    /// uri → type → its ranges there (never an empty list).
    ranges: HashMap<String, BTreeMap<String, Vec<Value>>>,
}

/// A type's name among those of every extension.
pub(crate) fn type_name(extension: &str, key: &str) -> String {
    format!("{extension}/{key}")
}

/// `osscode/decorationType`'s params. No style: the type is gone.
fn type_json(name: &str, style: Option<&Value>) -> Value {
    json!({ "type": name, "style": style })
}

impl Decorations {
    /// The params that tell of the new type; `None` when there are too many.
    pub(crate) fn create_type(&mut self, name: &str, style: &DecorationStyle) -> Option<Value> {
        if self.types.len() >= MAX_TYPES && !self.types.contains_key(name) {
            return None;
        }
        let style = style_json(style);
        let params = type_json(name, Some(&style));
        self.types.insert(name.to_string(), style);
        Some(params)
    }

    pub(crate) fn remove_type(&mut self, name: &str) -> Option<Value> {
        self.types.remove(name)?;
        self.ranges.retain(|_, types| {
            types.remove(name);
            !types.is_empty()
        });
        Some(type_json(name, None))
    }

    /// The types of one extension.
    pub(crate) fn types_of(&self, extension: &str) -> Vec<String> {
        let prefix = type_name(extension, "");
        self.types
            .keys()
            .filter(|name| name.starts_with(&prefix))
            .cloned()
            .collect()
    }

    pub(crate) fn all_types(&self) -> Vec<Value> {
        self.types
            .iter()
            .map(|(name, style)| type_json(name, Some(style)))
            .collect()
    }

    /// Whether there is something to tell: a type nobody knows has no ranges.
    pub(crate) fn set(&mut self, name: &str, uri: &Uri, decorations: &[Decoration]) -> bool {
        if !self.types.contains_key(name) {
            return false;
        }
        let types = self.ranges.entry(uri.to_string()).or_default();
        types.remove(name);
        let room = MAX_RANGES_PER_URI.saturating_sub(types.values().map(Vec::len).sum());
        let ranges: Vec<Value> = decorations.iter().take(room).map(decoration_json).collect();
        if !ranges.is_empty() {
            types.insert(name.to_string(), ranges);
        }
        if types.is_empty() {
            self.ranges.remove(&uri.to_string());
        }
        true
    }

    /// The types `uri` has ranges of.
    pub(crate) fn types_in(&self, uri: &Uri) -> Vec<String> {
        self.ranges
            .get(&uri.to_string())
            .map(|types| types.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// `osscode/decorations`' params, for a client that calls the document
    /// `shown`.
    pub(crate) fn ranges_json(&self, name: &str, uri: &Uri, shown: &str) -> Value {
        let ranges = self
            .ranges
            .get(&uri.to_string())
            .and_then(|types| types.get(name));
        json!({
            "uri": shown,
            "type": name,
            "decorations": ranges.map(Vec::as_slice).unwrap_or_default(),
        })
    }

    pub(crate) fn forget(&mut self, uri: &Uri) {
        self.ranges.remove(&uri.to_string());
    }
}

/// An object with the fields that have a value.
fn object<const N: usize>(fields: [(&str, Option<Value>); N]) -> Map<String, Value> {
    fields
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value?)))
        .collect()
}

fn color(color: &Option<DecorationColor>) -> Option<Value> {
    Some(match color.as_ref()? {
        DecorationColor::Value(color) => json!(color.to_string()),
        DecorationColor::Theme(id) => json!({ "theme": id }),
    })
}

fn text(value: &Option<String>) -> Option<Value> {
    value.as_ref().map(|value| json!(value))
}

fn uri(value: &Option<Uri>) -> Option<Value> {
    value.as_ref().map(|value| json!(value.to_string()))
}

fn attachment(value: &Option<DecorationAttachment>) -> Option<Value> {
    let value = value.as_ref()?;
    Some(Value::Object(object([
        ("content_text", text(&value.content_text)),
        ("content_icon", uri(&value.content_icon)),
        ("color", color(&value.color)),
        ("background_color", color(&value.background_color)),
        ("border_color", color(&value.border_color)),
        ("border", text(&value.border)),
        ("font_style", text(&value.font_style)),
        ("font_weight", text(&value.font_weight)),
        ("text_decoration", text(&value.text_decoration)),
        ("margin", text(&value.margin)),
        ("width", text(&value.width)),
        ("height", text(&value.height)),
    ])))
}

fn appearance(value: &DecorationAppearance) -> Map<String, Value> {
    object([
        ("color", color(&value.color)),
        ("background_color", color(&value.background_color)),
        ("border_color", color(&value.border_color)),
        ("outline_color", color(&value.outline_color)),
        ("overview_ruler_color", color(&value.overview_ruler_color)),
        ("opacity", text(&value.opacity)),
        ("border", text(&value.border)),
        ("border_radius", text(&value.border_radius)),
        ("border_spacing", text(&value.border_spacing)),
        ("border_style", text(&value.border_style)),
        ("border_width", text(&value.border_width)),
        ("outline", text(&value.outline)),
        ("outline_style", text(&value.outline_style)),
        ("outline_width", text(&value.outline_width)),
        ("font_style", text(&value.font_style)),
        ("font_weight", text(&value.font_weight)),
        ("text_decoration", text(&value.text_decoration)),
        ("letter_spacing", text(&value.letter_spacing)),
        ("cursor", text(&value.cursor)),
        ("gutter_icon", uri(&value.gutter_icon)),
        ("gutter_icon_size", text(&value.gutter_icon_size)),
        ("before", attachment(&value.before)),
        ("after", attachment(&value.after)),
    ])
}

fn style_json(style: &DecorationStyle) -> Value {
    let (grows_at_start, grows_at_end) = match style.range_behavior {
        DecorationRangeBehavior::OpenOpen => (true, true),
        DecorationRangeBehavior::ClosedClosed => (false, false),
        DecorationRangeBehavior::OpenClosed => (true, false),
        DecorationRangeBehavior::ClosedOpen => (false, true),
    };
    let lane = match style.overview_ruler_lane {
        OverviewRulerLane::Left => "left",
        OverviewRulerLane::Center => "center",
        OverviewRulerLane::Right => "right",
        OverviewRulerLane::Full => "full",
    };
    let themed = |value: &Option<DecorationAppearance>| {
        value.as_ref().map(|value| Value::Object(appearance(value)))
    };
    let mut entry = appearance(&style.appearance);
    entry.extend(object([
        ("whole_line", Some(json!(style.whole_line))),
        ("grows_at_start", Some(json!(grows_at_start))),
        ("grows_at_end", Some(json!(grows_at_end))),
        ("overview_ruler_lane", Some(json!(lane))),
        ("light", themed(&style.light)),
        ("dark", themed(&style.dark)),
    ]));
    Value::Object(entry)
}

fn decoration_json(decoration: &Decoration) -> Value {
    let attachments = |value: &DecorationAttachments| {
        object([
            ("before", attachment(&value.before)),
            ("after", attachment(&value.after)),
        ])
    };
    let themed = |value: &Option<DecorationAttachments>| {
        value
            .as_ref()
            .map(|value| Value::Object(attachments(value)))
    };
    let hover: Vec<Value> = decoration.hover.iter().map(markup_json).collect();
    let mut entry = attachments(&decoration.attachments);
    entry.extend(object([
        ("range", Some(range_json(decoration.range))),
        ("hover", (!hover.is_empty()).then_some(Value::Array(hover))),
        ("light", themed(&decoration.light)),
        ("dark", themed(&decoration.dark)),
    ]));
    Value::Object(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_api::workspace::{Position, Range};

    fn ranges(count: usize) -> Vec<Decoration> {
        let range = Range::new(Position::new(0, 0), Position::new(0, 1));
        let decoration = Decoration {
            range,
            hover: Vec::new(),
            attachments: DecorationAttachments::default(),
            light: None,
            dark: None,
        };
        vec![decoration; count]
    }

    #[test]
    fn a_document_has_at_most_so_many_ranges_and_types_are_counted() {
        let uri = Uri::parse("file:///w/a.txt").unwrap();
        let mut decorations = Decorations::default();
        for index in 0..MAX_TYPES {
            let name = type_name("e", &index.to_string());
            assert!(decorations
                .create_type(&name, &DecorationStyle::default())
                .is_some());
        }
        assert_eq!(
            decorations.create_type("e/more", &DecorationStyle::default()),
            None
        );
        assert!(!decorations.set("e/more", &uri, &ranges(1)));

        assert!(decorations.set("e/0", &uri, &ranges(MAX_RANGES_PER_URI - 1)));
        assert!(decorations.set("e/1", &uri, &ranges(5)));
        let kept = decorations.ranges_json("e/1", &uri, "u");
        assert_eq!(kept["decorations"].as_array().unwrap().len(), 1);
        // Setting a type again counts its ranges once.
        assert!(decorations.set("e/0", &uri, &ranges(MAX_RANGES_PER_URI - 1)));
        assert_eq!(decorations.types_in(&uri), ["e/0", "e/1"]);
        decorations.remove_type("e/0");
        decorations.set("e/1", &uri, &[]);
        assert!(decorations.ranges.is_empty());
    }

    #[test]
    fn an_extension_has_its_own_types_only() {
        let mut decorations = Decorations::default();
        for name in ["a.b/1", "a.b/2", "a.bc/1"] {
            decorations.create_type(name, &DecorationStyle::default());
        }
        assert_eq!(decorations.types_of("a.b"), ["a.b/1", "a.b/2"]);
    }
}
