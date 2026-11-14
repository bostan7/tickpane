//! Skins: how the widget looks, from a small JSON file.
//!
//! Skins come from strangers, so a skin is data only, and every value in it
//! is checked before any of it is used. A skin names colours, sizes and a
//! font; each one becomes a CSS variable that the pages set on their root
//! element, and nothing else. A skin with any problem is refused as a whole,
//! with a message that says what is wrong, and the look in use stays.
//!
//! Which keys a skin may have, what kind of value each takes and which CSS
//! variables it sets all come from one table, `src/lib/skin-variables.json`,
//! which the pages read as well. The format itself is described for skin
//! makers in `docs/skins/tickpane-skin.schema.json`.
//!
//! The built-in skins are files of the same format, compiled in and checked by
//! the same code. Installed skins live in the `skins` folder beside
//! `settings.json`.

mod shell;

pub use shell::{open_folder, pick_file};
// For backups (backup.rs): the same dialogs with other titles and filters.
pub use shell::{pick_backup_file, save_backup_file};
// For the Markdown notes' folder (main.rs).
pub use shell::pick_folder;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::effects::{self, Rgb};

/// No skin needs more; a bigger file is refused before it is read in full.
pub const MAX_BYTES: u64 = 64 * 1024;
/// At most this many files of the skins folder are looked at.
pub const MAX_FILES: usize = 100;
/// What the name of a skin file ends with.
pub const EXTENSION: &str = ".tickpane-skin.json";
pub const DEFAULT_ID: &str = "builtin:default";
const BUILT_IN_PREFIX: &str = "builtin:";
const INSTALLED_PREFIX: &str = "installed:";
/// The density of the glass a skin has when it does not say, in percent: the
/// glass the widget has always had.
pub const DEFAULT_GLASS: u8 = 60;
/// The user's opacity at which a skin's glass is exactly what the skin says.
const NORMAL_USER_OPACITY: u32 = 60;
const MIN_GLASS: u32 = 10;
const MAX_GLASS: u32 = 100;
/// The formats this version reads.
const FORMAT: u64 = 1;
/// How many problems a message lists at most.
const MAX_PROBLEMS: usize = 5;
/// How much of a bad value a message repeats, in characters.
const ECHO: usize = 40;
const MAX_SLUG: usize = 40;
const NOT_AN_OBJECT: &str = "The file must hold one JSON object, { … }, with the skin's settings.";

const TABLE_JSON: &str = include_str!("../../src/lib/skin-variables.json");

/// The skins that come with Tickpane, in the order they are offered.
const BUILT_INS: [(&str, &str); 4] = [
    ("default", include_str!("../skins/default.tickpane-skin.json")),
    ("midnight", include_str!("../skins/midnight.tickpane-skin.json")),
    ("paper", include_str!("../skins/paper.tickpane-skin.json")),
    ("contrast", include_str!("../skins/contrast.tickpane-skin.json")),
];

// ---------------------------------------------------------------------------
// The table

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
    Color,
    /// `#rgb` or `#rrggbb`, no alpha: the glass tint.
    Rgb,
    /// A whole number in the entry's range: the glass density.
    Percent,
    /// A number with at most one decimal in the entry's range, in CSS pixels.
    Px,
    /// The name of an installed font family.
    Font,
    /// `dark` or `light`.
    Scheme,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// The CSS variables the key sets, all to the same value.
    pub vars: Vec<String>,
    pub kind: Kind,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Debug)]
pub enum Node {
    /// A key at the top level of a skin, such as `scheme`.
    Entry(Entry),
    /// A section, such as `colors`, and the keys in it.
    Section(BTreeMap<String, Entry>),
}

/// The table of keys, compiled in from `src/lib/skin-variables.json`.
pub fn table() -> &'static BTreeMap<String, Node> {
    static TABLE: OnceLock<BTreeMap<String, Node>> = OnceLock::new();
    // A test proves the compiled-in table reads.
    TABLE.get_or_init(|| parse_table(TABLE_JSON).expect("src/lib/skin-variables.json is not a valid table"))
}

fn parse_table(text: &str) -> Result<BTreeMap<String, Node>, String> {
    let root: serde_json::Map<String, Value> = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let mut table = BTreeMap::new();
    for (key, value) in root {
        let object = value.as_object().ok_or_else(|| format!("{key}: not an object"))?;
        let node = if object.contains_key("kind") {
            Node::Entry(parse_entry(&key, &value)?)
        } else {
            let mut section = BTreeMap::new();
            for (inner, entry) in object {
                section.insert(inner.clone(), parse_entry(&format!("{key}.{inner}"), entry)?);
            }
            Node::Section(section)
        };
        table.insert(key, node);
    }
    Ok(table)
}

fn parse_entry(path: &str, value: &Value) -> Result<Entry, String> {
    let kind = match value.get("kind").and_then(Value::as_str) {
        Some("color") => Kind::Color,
        Some("rgb") => Kind::Rgb,
        Some("percent") => Kind::Percent,
        Some("px") => Kind::Px,
        Some("font") => Kind::Font,
        Some("scheme") => Kind::Scheme,
        other => return Err(format!("{path}: unknown kind {other:?}")),
    };
    let vars = value
        .get("vars")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{path}: no vars"))?
        .iter()
        .map(|var| var.as_str().filter(|var| var.starts_with("--")).map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| format!("{path}: a var is not a CSS variable name"))?;
    let ranged = matches!(kind, Kind::Percent | Kind::Px);
    let (min, max) = match (value.get("min").and_then(Value::as_f64), value.get("max").and_then(Value::as_f64)) {
        (Some(min), Some(max)) if ranged && 0.0 <= min && min <= max => (min, max),
        (None, None) if !ranged => (0.0, 0.0),
        _ => return Err(format!("{path}: a range is wrong or missing")),
    };
    Ok(Entry { vars, kind, min, max })
}

// ---------------------------------------------------------------------------
// What a skin is, once checked

/// A skin that passed every check: its description, and the CSS variables
/// it sets, in the forms the pages accept.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: Option<String>,
    /// CSS variable names from the table, with their values.
    pub vars: BTreeMap<String, String>,
    /// The colour of the glass.
    pub tint: Rgb,
    /// The density of the glass at the user's normal opacity, in percent.
    pub glass: u8,
}

impl Skin {
    pub fn look(&self, id: &str) -> SkinLook {
        SkinLook { id: id.to_string(), name: self.name.clone(), vars: self.vars.clone() }
    }

    fn summary(&self, id: &str) -> SkinSummary {
        SkinSummary {
            id: id.to_string(),
            name: self.name.clone(),
            author: self.author.clone(),
            version: self.version.clone(),
            description: self.description.clone(),
            built_in: id.starts_with(BUILT_IN_PREFIX),
            vars: self.vars.clone(),
            problem: None,
        }
    }
}

/// What the pages apply. Mirrored by `SkinLook` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkinLook {
    pub id: String,
    pub name: String,
    pub vars: BTreeMap<String, String>,
}

/// One skin on offer. Mirrored by `SkinSummary` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinSummary {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: Option<String>,
    pub built_in: bool,
    /// For a preview; empty for a file that is broken.
    pub vars: BTreeMap<String, String>,
    /// What is wrong with a broken file in the skins folder.
    pub problem: Option<String>,
}

/// What `install` did.
#[derive(Clone, Debug, Serialize)]
pub struct Installed {
    pub skin: SkinSummary,
    /// A skin of the same name was there already and has been replaced.
    pub updated: bool,
}

/// Why a skin was refused: one or more sentences for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinError {
    pub problems: Vec<String>,
    /// The file could not be read for a reason that may pass (locked, no
    /// access for a moment), as opposed to missing or not a skin.
    pub transient: bool,
}

impl SkinError {
    fn one(problem: impl Into<String>) -> Self {
        SkinError { problems: vec![problem.into()], transient: false }
    }

    /// The first problem as a phrase, for the start-up notice.
    fn reason(&self) -> String {
        let first = self.problems.first().map_or("", String::as_str).trim_end_matches('.');
        let mut chars = first.chars();
        let phrase = match (chars.next(), chars.next()) {
            // "The file is missing" reads better inside brackets as "the file is missing".
            (Some(start), Some(next)) if start.is_ascii_uppercase() && next.is_lowercase() => {
                format!("{}{}", start.to_ascii_lowercase(), &first[1..])
            }
            _ => first.to_string(),
        };
        match self.problems.len() {
            0 | 1 => phrase,
            2 => format!("{phrase}, and 1 more problem"),
            more => format!("{phrase}, and {} more problems", more - 1),
        }
    }
}

impl fmt::Display for SkinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown: Vec<&str> = self.problems.iter().take(MAX_PROBLEMS).map(String::as_str).collect();
        write!(formatter, "{}", shown.join(" "))?;
        let rest = self.problems.len().saturating_sub(MAX_PROBLEMS);
        match rest {
            0 => Ok(()),
            1 => write!(formatter, " And 1 more problem."),
            rest => write!(formatter, " And {rest} more problems."),
        }
    }
}

impl From<SkinError> for String {
    fn from(error: SkinError) -> String {
        error.to_string()
    }
}

// ---------------------------------------------------------------------------
// Reading a skin file

/// The top level of a skin file. Unknown keys and keys given twice are
/// refused by serde; the values are checked afterwards, so that one message
/// can name several problems. `present` makes `null` a value to refuse
/// rather than the same as leaving a key out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSkin {
    #[serde(rename = "$schema", default, deserialize_with = "present")]
    schema: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    format: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    name: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    author: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    version: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    description: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    scheme: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    colors: Option<Section>,
    #[serde(default, deserialize_with = "present")]
    glass: Option<Section>,
    #[serde(default, deserialize_with = "present")]
    font: Option<Section>,
    #[serde(default, deserialize_with = "present")]
    shape: Option<Section>,
    #[serde(default, deserialize_with = "present")]
    spacing: Option<Section>,
}

/// The keys of the top level that the table describes.
const TABLE_KEYS: [&str; 6] = ["scheme", "colors", "glass", "font", "shape", "spacing"];

impl RawSkin {
    fn entry(&self, key: &str) -> Option<&Value> {
        match key {
            "scheme" => self.scheme.as_ref(),
            _ => None,
        }
    }

    fn section(&self, key: &str) -> Option<&Section> {
        match key {
            "colors" => self.colors.as_ref(),
            "glass" => self.glass.as_ref(),
            "font" => self.font.as_ref(),
            "shape" => self.shape.as_ref(),
            "spacing" => self.spacing.as_ref(),
            _ => None,
        }
    }
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// A section as it is in the file: its keys in order, a key given twice
/// included, or what was there instead of an object.
enum Section {
    Entries(Vec<(String, Value)>),
    NotAnObject(String),
}

impl<'de> Deserialize<'de> for Section {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SectionVisitor)
    }
}

struct SectionVisitor;

impl<'de> Visitor<'de> for SectionVisitor {
    type Value = Section;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a section")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Section, A::Error> {
        let mut entries = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            entries.push((key, map.next_value::<Value>()?));
        }
        Ok(Section::Entries(entries))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Section, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Section::NotAnObject("a list".into()))
    }

    fn visit_str<E>(self, text: &str) -> Result<Section, E> {
        Ok(Section::NotAnObject(echo(text)))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Section, E> {
        Ok(Section::NotAnObject(value.to_string()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Section, E> {
        Ok(Section::NotAnObject(value.to_string()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Section, E> {
        Ok(Section::NotAnObject(value.to_string()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Section, E> {
        Ok(Section::NotAnObject(value.to_string()))
    }

    fn visit_unit<E>(self) -> Result<Section, E> {
        Ok(Section::NotAnObject("null".into()))
    }
}

/// Reads a skin file, refusing one over `MAX_BYTES` without reading more of it.
pub fn read_file(path: &Path) -> Result<Vec<u8>, SkinError> {
    let file = File::open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => SkinError::one("The file is missing."),
        _ => SkinError { transient: true, ..SkinError::one(format!("The file could not be read ({error}).")) },
    })?;
    if file.metadata().is_ok_and(|metadata| !metadata.is_file()) {
        return Err(SkinError::one("That is a folder, not a skin file."));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|error| SkinError {
        transient: true,
        ..SkinError::one(format!("The file could not be read ({error})."))
    })?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(SkinError::one("The file is larger than 64 KiB, which no skin needs."));
    }
    Ok(bytes)
}

/// Checks a skin file's contents and gives the skin they describe.
pub fn parse(bytes: &[u8]) -> Result<Skin, SkinError> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(SkinError::one("The file is larger than 64 KiB, which no skin needs."));
    }
    // Some editors on Windows put a byte-order mark first, as settings.rs allows too.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| SkinError::one("The file is not UTF-8 text."))?;
    if text.trim().is_empty() {
        return Err(SkinError::one("The file is empty."));
    }
    // serde would also read a struct from a list of its values in order.
    if !text.trim_start().starts_with('{') {
        return Err(SkinError::one(NOT_AN_OBJECT));
    }
    let raw: RawSkin = serde_json::from_str(text).map_err(json_problem)?;
    check(&raw)
}

/// A message for what serde found, repeating no more than `ECHO` characters of the file.
fn json_problem(error: serde_json::Error) -> SkinError {
    let message = error.to_string();
    let at = format!("line {}, column {}", error.line(), error.column());
    if message.contains("recursion limit") {
        return SkinError::one("The file is nested too deeply to be a skin.");
    }
    if let Some(rest) = message.strip_prefix("unknown field `") {
        let key = rest.split_once("`, expected").map_or(rest, |(key, _)| key);
        return SkinError::one(format!("{}: a skin has no such setting.", echo_key(key)));
    }
    if let Some(rest) = message.strip_prefix("duplicate field `") {
        let key = rest.split('`').next().unwrap_or_default();
        return SkinError::one(format!("{}: is given twice.", echo_key(key)));
    }
    match error.classify() {
        serde_json::error::Category::Data => SkinError::one(NOT_AN_OBJECT),
        serde_json::error::Category::Syntax | serde_json::error::Category::Eof => {
            let what = message.split(" at line ").next().unwrap_or_default();
            SkinError::one(format!("The file is not valid JSON ({}, at {at}).", sanitise(what, 80)))
        }
        serde_json::error::Category::Io => SkinError::one("The file could not be read."),
    }
}

/// Checks every value, collecting the problems.
fn check(raw: &RawSkin) -> Result<Skin, SkinError> {
    let mut problems = Vec::new();

    if let Some(schema) = &raw.schema {
        match schema.as_str() {
            Some(text) if text.chars().count() <= 200 && !text.chars().any(is_forbidden_char) => {}
            Some(_) => problems.push("$schema: must be a link to the schema of at most 200 characters.".into()),
            None => problems.push(format!("$schema: {} is not text.", describe(schema))),
        }
    }
    match &raw.format {
        None => problems.push("format: is missing. Write \"format\": 1.".into()),
        Some(value) => match value.as_u64() {
            Some(FORMAT) => {}
            Some(newer) if newer > FORMAT => problems.push(format!(
                "format: {newer} is a newer skin format than this version of Tickpane reads. It reads format 1."
            )),
            _ => problems.push(format!("format: {} is not a skin format. Use 1.", describe(value))),
        },
    }
    let name = text_field(&mut problems, "name", raw.name.as_ref(), 40, true);
    let author = text_field(&mut problems, "author", raw.author.as_ref(), 60, true);
    let version = text_field(&mut problems, "version", raw.version.as_ref(), 20, true);
    if let Some(version) = &version {
        if !version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-')) {
            problems.push(format!(
                "version: {} is not a version. Use letters, digits, dots, + and -, like 1.0.0.",
                echo(version)
            ));
        }
    }
    let description = text_field(&mut problems, "description", raw.description.as_ref(), 200, false);

    let mut out = Out::default();
    for key in TABLE_KEYS {
        match table().get(key) {
            Some(Node::Entry(entry)) => {
                if let Some(value) = raw.entry(key) {
                    apply(&mut problems, &mut out, key, entry, value);
                }
            }
            Some(Node::Section(entries)) => match raw.section(key) {
                None => {}
                Some(Section::NotAnObject(what)) => problems.push(format!(
                    "{key}: {what} is not a section. Write it as an object, like \"{key}\": {{ … }}."
                )),
                Some(Section::Entries(list)) => {
                    let mut seen = BTreeSet::new();
                    for (inner, value) in list {
                        let path = format!("{key}.{}", echo_key(inner));
                        if !seen.insert(inner.as_str()) {
                            problems.push(format!("{path}: is given twice."));
                        } else if let Some(entry) = entries.get(inner) {
                            apply(&mut problems, &mut out, &path, entry, value);
                        } else {
                            problems.push(format!("{path}: a skin has no such setting."));
                        }
                    }
                }
            },
            // The table and `TABLE_KEYS` are kept the same by a test.
            None => {}
        }
    }

    match (name, author, version) {
        (Some(name), Some(author), Some(version)) if problems.is_empty() => Ok(Skin {
            name,
            author,
            version,
            description,
            vars: out.vars,
            tint: out.tint.unwrap_or(effects::DEFAULT_RGB),
            glass: out.glass.unwrap_or(DEFAULT_GLASS),
        }),
        _ => Err(SkinError { problems, transient: false }),
    }
}

#[derive(Default)]
struct Out {
    vars: BTreeMap<String, String>,
    tint: Option<Rgb>,
    glass: Option<u8>,
}

/// Checks one value against its entry in the table and, if it is good, sets
/// the entry's variables to it in the emitted form.
fn apply(problems: &mut Vec<String>, out: &mut Out, path: &str, entry: &Entry, value: &Value) {
    if value.is_null() {
        problems.push(format!("{path}: null is not allowed. Leave the key out to keep the default look."));
        return;
    }
    let range = || format!("from {} to {}", number_text(entry.min), number_text(entry.max));
    let emitted = match entry.kind {
        Kind::Color => match value.as_str().and_then(|text| hex(text, true)) {
            Some([red, green, blue, alpha]) => format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}"),
            None => {
                problems.push(format!(
                    "{path}: {} is not a colour. Use #rgb, #rgba, #rrggbb or #rrggbbaa.",
                    describe(value)
                ));
                return;
            }
        },
        Kind::Rgb => match value.as_str().and_then(|text| hex(text, false)) {
            Some([red, green, blue, _]) => {
                out.tint = Some(Rgb { red, green, blue });
                format!("{red}, {green}, {blue}")
            }
            None => {
                problems.push(format!(
                    "{path}: {} is not a glass colour. Use #rgb or #rrggbb, without transparency.",
                    describe(value)
                ));
                return;
            }
        },
        Kind::Percent => match value.as_u64() {
            Some(percent) if (entry.min..=entry.max).contains(&(percent as f64)) => {
                out.glass = Some(percent as u8);
                String::new()
            }
            _ => {
                problems.push(format!("{path}: {} is not allowed. Use a whole number {}.", describe(value), range()));
                return;
            }
        },
        Kind::Px => match value.as_f64().and_then(|number| tenths(number)) {
            Some(tenths) if (entry.min..=entry.max).contains(&(tenths as f64 / 10.0)) => match tenths % 10 {
                0 => format!("{}px", tenths / 10),
                rest => format!("{}.{rest}px", tenths / 10),
            },
            _ => {
                problems.push(format!(
                    "{path}: {} is not allowed. Use a number {}, with at most one decimal.",
                    describe(value),
                    range()
                ));
                return;
            }
        },
        Kind::Font => match value.as_str().filter(|name| is_font_name(name)) {
            Some(name) => format!("\"{name}\""),
            None => {
                problems.push(format!(
                    "{path}: {} is not a font name. Use the name of a font installed in Windows, like \"Segoe UI\": \
                     up to 48 letters, digits, spaces, dots, dashes and underscores.",
                    describe(value)
                ));
                return;
            }
        },
        Kind::Scheme => match value.as_str() {
            Some(scheme @ ("dark" | "light")) => scheme.to_string(),
            _ => {
                problems.push(format!("{path}: {} is not a scheme. Use \"dark\" or \"light\".", describe(value)));
                return;
            }
        },
    };
    if entry.kind != Kind::Percent {
        for var in &entry.vars {
            out.vars.insert(var.clone(), emitted.clone());
        }
    }
}

/// A number in tenths, if it has at most one decimal and is not negative.
fn tenths(number: f64) -> Option<u32> {
    let scaled = number * 10.0;
    let rounded = scaled.round();
    let whole = number.is_finite() && (scaled - rounded).abs() < 1e-6 && (0.0..=1e6).contains(&rounded);
    whole.then_some(rounded as u32)
}

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 {
        format!("{number:.0}")
    } else {
        number.to_string()
    }
}

/// The red, green, blue and alpha of a hex colour; alpha only if `alpha` allows it.
fn hex(text: &str, alpha: bool) -> Option<[u8; 4]> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let nibble = |index: usize| u8::from_str_radix(&digits[index..=index], 16).ok();
    let byte = |index: usize| u8::from_str_radix(&digits[index..index + 2], 16).ok();
    match digits.len() {
        3 => Some([nibble(0)? * 17, nibble(1)? * 17, nibble(2)? * 17, 255]),
        4 if alpha => Some([nibble(0)? * 17, nibble(1)? * 17, nibble(2)? * 17, nibble(3)? * 17]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 if alpha => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

/// `^[A-Za-z0-9][A-Za-z0-9 ._-]*$`, 1 to 48 characters, no double or trailing space.
fn is_font_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-');
    (1..=48).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(allowed)
        && !name.contains("  ")
        && !name.ends_with(' ')
}

/// A text field: trimmed, not empty, at most `max` characters, and without
/// anything that could be read as markup, an address or hidden text.
fn text_field(problems: &mut Vec<String>, path: &str, value: Option<&Value>, max: usize, required: bool) -> Option<String> {
    let Some(value) = value else {
        if required {
            problems.push(format!("{path}: is missing."));
        }
        return None;
    };
    let Some(text) = value.as_str() else {
        problems.push(match value {
            Value::Null => format!("{path}: null is not allowed. Write text, or leave the key out."),
            _ => format!("{path}: {} is not text.", describe(value)),
        });
        return None;
    };
    if let Some(what) = offence(text) {
        problems.push(format!("{path}: must not contain {what}."));
        return None;
    }
    let text = text.trim();
    if text.is_empty() {
        problems.push(format!("{path}: is empty."));
        return None;
    }
    if text.chars().count() > max {
        problems.push(format!("{path}: is longer than {max} characters."));
        return None;
    }
    Some(text.to_string())
}

/// What a text field has that it must not, if anything.
fn offence(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    if text.chars().any(is_control) {
        Some("control characters")
    } else if text.chars().any(is_direction_mark) {
        Some("characters that change the direction of text")
    } else if text.chars().any(is_invisible) {
        Some("invisible characters")
    } else if text.contains(['<', '>']) {
        Some("< or >")
    } else if lower.contains("://") {
        Some("a web address")
    } else if lower.contains("url(") {
        Some("url(")
    } else {
        None
    }
}

/// C0 and C1 controls and DEL, and the line and paragraph separators.
fn is_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{2028}' | '\u{2029}' | '\u{FEFF}')
}

/// The bidi embedding, override and isolate controls, and the direction marks.
fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

/// Format characters that show nothing: the soft hyphen, zero-width spaces
/// and joiners, the word joiner and invisible operators, the Mongolian vowel
/// separator, the interlinear annotation characters and the tag characters.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}' | '\u{180E}' | '\u{200B}'..='\u{200D}' | '\u{2060}'..='\u{2064}' | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn is_forbidden_char(c: char) -> bool {
    is_control(c) || is_direction_mark(c) || is_invisible(c)
}

/// At most `limit` characters of a text, with anything invisible or
/// misleading replaced, for repeating in a message.
fn sanitise(text: &str, limit: usize) -> String {
    let mut out: String =
        text.chars().take(limit).map(|c| if is_forbidden_char(c) { '\u{FFFD}' } else { c }).collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

/// A text value in quotes, shortened.
fn echo(text: &str) -> String {
    format!("\"{}\"", sanitise(text, ECHO))
}

/// A key from the file, for a path in a message.
fn echo_key(key: &str) -> String {
    sanitise(key, ECHO)
}

/// A value, as a message names it.
fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => sanitise(&number.to_string(), ECHO),
        Value::String(text) => echo(text),
        Value::Array(_) => "a list".into(),
        Value::Object(_) => "an object".into(),
    }
}

// ---------------------------------------------------------------------------
// Ids, the skins folder, installing and removing

/// The file name a skin of this name is installed under, without the extension.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(MAX_SLUG).collect();
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "skin".to_string()
    } else if is_device_name(slug) {
        // Windows sends a file named like a device to the device.
        format!("{slug}-skin")
    } else {
        slug.to_string()
    }
}

/// The names Windows keeps for devices, whatever the extension.
fn is_device_name(stem: &str) -> bool {
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| matches!(rest.as_bytes(), [b'1'..=b'9']))
    };
    matches!(stem, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// An id a settings file may hold: a built-in skin, or an installed one by a
/// file name that could be in the skins folder. Anything else is read as Default.
pub fn is_plausible_id(id: &str) -> bool {
    if let Some(name) = id.strip_prefix(BUILT_IN_PREFIX) {
        return BUILT_INS.iter().any(|(built_in, _)| *built_in == name);
    }
    id.strip_prefix(INSTALLED_PREFIX).is_some_and(|stem| {
        (1..=200).contains(&stem.chars().count())
            && stem != "."
            && stem != ".."
            && !stem.chars().any(|c| is_forbidden_char(c) || "/\\:*?\"<>|".contains(c))
    })
}

fn built_in(name: &str) -> Option<Skin> {
    let (_, text) = BUILT_INS.iter().find(|(built_in, _)| *built_in == name)?;
    // Each built-in passes, as a test proves.
    parse(text.as_bytes()).ok()
}

/// The skin files in the folder, as (stem, path), sorted by file name: at
/// most `MAX_FILES`, only files ending in `EXTENSION`, and no links.
pub fn installed_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files = all_installed_files(dir);
    files.truncate(MAX_FILES);
    files
}

/// Every skin file in the folder, sorted, without the limit.
fn all_installed_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let stem_length = name.len().checked_sub(EXTENSION.len())?;
            let (stem, extension) = (name.get(..stem_length)?, name.get(stem_length..)?);
            (extension.eq_ignore_ascii_case(EXTENSION) && !stem.is_empty()).then(|| (stem.to_string(), entry.path()))
        })
        .collect();
    files.sort();
    files
}

/// The path of an installed skin, found in the folder's own listing so that
/// an id can never lead outside it.
fn installed_path(dir: &Path, id: &str) -> Option<PathBuf> {
    let stem = id.strip_prefix(INSTALLED_PREFIX)?;
    installed_files(dir).into_iter().find(|(name, _)| name == stem).map(|(_, path)| path)
}

/// Loads a skin by id: a built-in, or a file in the skins folder.
pub fn load(dir: &Path, id: &str) -> Result<Skin, SkinError> {
    if let Some(name) = id.strip_prefix(BUILT_IN_PREFIX) {
        return built_in(name).ok_or_else(|| SkinError::one("Tickpane has no built-in skin of that name."));
    }
    if !id.starts_with(INSTALLED_PREFIX) {
        return Err(SkinError::one("That is not a skin."));
    }
    let path = installed_path(dir, id).ok_or_else(|| SkinError::one("The file is missing."))?;
    parse(&read_file(&path)?)
}

/// Every skin on offer: the built-ins in their order, then the installed
/// ones by name, broken files included with their problem.
pub fn list(dir: &Path) -> Vec<SkinSummary> {
    let mut skins: Vec<SkinSummary> = BUILT_INS
        .iter()
        .filter_map(|(name, _)| built_in(name).map(|skin| skin.summary(&format!("{BUILT_IN_PREFIX}{name}"))))
        .collect();
    let mut installed: Vec<SkinSummary> = installed_files(dir)
        .into_iter()
        .map(|(stem, path)| {
            let id = format!("{INSTALLED_PREFIX}{stem}");
            match read_file(&path).and_then(|bytes| parse(&bytes)) {
                Ok(skin) => skin.summary(&id),
                Err(error) => SkinSummary {
                    id,
                    name: sanitise(&format!("{stem}{EXTENSION}"), 80),
                    author: String::new(),
                    version: String::new(),
                    description: None,
                    built_in: false,
                    vars: BTreeMap::new(),
                    problem: Some(error.to_string()),
                },
            }
        })
        .collect();
    installed.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    skins.extend(installed);
    skins
}

/// Checks a skin file and, if it passes, copies it into the skins folder
/// under its slug, replacing one of the same name. A file that does not pass
/// changes nothing.
pub fn install(dir: &Path, source: &Path) -> Result<Installed, SkinError> {
    if !source.is_absolute() {
        return Err(SkinError::one("Choose the skin file again."));
    }
    let bytes = read_file(source)?;
    install_bytes(dir, &bytes)
}

/// The same as `install`, for a skin file whose contents are in hand already
/// (a backup carries them): checked, and then saved under its slug.
pub fn install_bytes(dir: &Path, bytes: &[u8]) -> Result<Installed, SkinError> {
    let skin = parse(bytes)?;
    let slug = slug(&skin.name);
    let target = dir.join(format!("{slug}{EXTENSION}"));
    let updated = target.exists();
    if updated {
        // Only a skin of the same name is updated; another one that happens
        // to have the same file name is not replaced behind the user's back.
        if let Ok(existing) = read_file(&target).and_then(|old| parse(&old)) {
            if existing.name != skin.name {
                return Err(SkinError::one(format!(
                    "Another skin, {}, is installed under the same file name. Remove it first, or give yours another name.",
                    echo(&existing.name)
                )));
            }
        }
    } else if all_installed_files(dir).len() >= MAX_FILES {
        return Err(SkinError::one(format!(
            "The skins folder already holds {MAX_FILES} skins. Remove some before installing more."
        )));
    }
    let write = || -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let temporary = dir.join(format!("{slug}{EXTENSION}.tmp"));
        fs::write(&temporary, bytes)?;
        fs::rename(&temporary, &target).inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
    };
    write().map_err(|error| SkinError::one(format!("The skin could not be saved in the skins folder ({error}).")))?;
    Ok(Installed { skin: skin.summary(&format!("{INSTALLED_PREFIX}{slug}")), updated })
}

/// Deletes an installed skin's file. Built-in skins cannot be removed.
pub fn remove(dir: &Path, id: &str) -> Result<(), String> {
    if id.starts_with(BUILT_IN_PREFIX) {
        return Err("Built-in skins cannot be removed.".into());
    }
    let path = installed_path(dir, id).ok_or("That skin is not in the skins folder any more.")?;
    fs::remove_file(&path).map_err(|error| format!("The skin could not be removed ({error})."))
}

/// What to start with.
#[derive(Debug)]
pub struct Start {
    pub id: String,
    pub skin: Skin,
    /// Set when the chosen skin could not be loaded and Default is used instead.
    pub notice: Option<String>,
    /// The choice should be forgotten: the skin is missing or not a skin. A
    /// file that only could not be read this time keeps the user's choice.
    pub reset: bool,
}

pub fn default_skin() -> Skin {
    built_in("default").expect("the Default skin is valid")
}

/// The skin to start with: the chosen one, or Default with a notice if it
/// cannot be loaded.
pub fn start(dir: &Path, id: &str) -> Start {
    match load(dir, id) {
        Ok(skin) => Start { id: id.to_string(), skin, notice: None, reset: false },
        Err(error) => {
            let label = id
                .strip_prefix(INSTALLED_PREFIX)
                .map_or_else(|| id.to_string(), |stem| format!("{stem}{EXTENSION}"));
            Start {
                id: DEFAULT_ID.to_string(),
                skin: default_skin(),
                notice: Some(notice(&label, &error)),
                reset: !error.transient,
            }
        }
    }
}

fn notice(label: &str, error: &SkinError) -> String {
    format!(
        "The skin \"{}\" could not be loaded ({}). Tickpane is using Default.",
        sanitise(label, ECHO),
        error.reason()
    )
}

/// How dense the glass is drawn, in percent, from the user's opacity slider
/// and the skin's own density: at the user's normal 60 it is the skin's.
pub fn effective_glass(user: u8, skin: u8) -> u8 {
    let value = (u32::from(user) * u32::from(skin) + NORMAL_USER_OPACITY / 2) / NORMAL_USER_OPACITY;
    value.clamp(MIN_GLASS, MAX_GLASS) as u8
}

#[cfg(test)]
mod tests;
