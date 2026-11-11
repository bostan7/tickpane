use super::*;

use std::path::PathBuf;

const EXAMPLE: &str = include_str!("../../../docs/skins/example.tickpane-skin.json");
const SCHEMA: &str = include_str!("../../../docs/skins/tickpane-skin.schema.json");
const MINIMAL: &str = r#"{"format":1,"name":"Mine","author":"Me","version":"1"}"#;

fn ok(text: &str) -> Skin {
    parse(text.as_bytes()).unwrap_or_else(|error| panic!("refused: {error}\n{text}"))
}

fn refused(text: &str) -> String {
    match parse(text.as_bytes()) {
        Ok(skin) => panic!("accepted: {skin:?}\n{text}"),
        Err(error) => error.to_string(),
    }
}

/// A minimal skin with `extra` added at its top level, like `"colors": {…}`.
fn with(extra: &str) -> String {
    format!(r#"{{"format":1,"name":"Mine","author":"Me","version":"1",{extra}}}"#)
}

/// A minimal skin with one text field set, or replaced, to `value`.
fn with_field(field: &str, value: &str) -> String {
    let mut skin: serde_json::Map<String, Value> = serde_json::from_str(MINIMAL).unwrap();
    skin.insert(field.into(), Value::String(value.into()));
    serde_json::to_string(&skin).unwrap()
}

fn colour(value: &str) -> String {
    with(&format!(r#""colors":{{"accent":{value}}}"#))
}

/// An empty folder of the test's own, under the temporary folder.
fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("tickpane-skins-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

// --- Valid skins ------------------------------------------------------------

#[test]
fn the_table_reads_and_matches_the_keys_the_reader_handles() {
    let keys: BTreeSet<&str> = table().keys().map(String::as_str).collect();
    assert_eq!(keys, TABLE_KEYS.into_iter().collect());
    for key in TABLE_KEYS {
        match &table()[key] {
            Node::Entry(_) => assert!(key == "scheme", "{key} must be handled by RawSkin::entry"),
            Node::Section(_) => assert!(key != "scheme", "{key} must be handled by RawSkin::section"),
        }
    }
}

#[test]
fn every_built_in_is_valid_and_default_names_nothing() {
    for (name, text) in BUILT_INS {
        let skin = parse(text.as_bytes()).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(skin.author, "Tickpane");
        if name == "default" {
            assert!(skin.vars.is_empty(), "Default must be exactly app.css");
            assert_eq!((skin.tint, skin.glass), (effects::DEFAULT_RGB, DEFAULT_GLASS));
        } else {
            // Each sets its glass and every colour, so none falls back to the dark default.
            assert!(text.contains("\"glass\""), "{name}");
            let Node::Section(colors) = &table()["colors"] else { panic!() };
            for entry in colors.values() {
                for var in &entry.vars {
                    assert!(skin.vars.contains_key(var), "{name} leaves {var} out");
                }
            }
        }
    }
    let paper = built_in("paper").unwrap();
    assert_eq!(paper.vars["--color-scheme"], "light");
    assert_eq!(paper.tint, Rgb { red: 0xf3, green: 0xf1, blue: 0xec });
    assert_eq!(paper.glass, 75);
    let contrast = built_in("contrast").unwrap();
    assert_eq!(contrast.vars["--text"], "#ffffffff");
    assert!(contrast.glass >= 85);
}

#[test]
fn the_example_in_the_docs_is_valid_and_sets_every_key() {
    assert!(EXAMPLE.contains(r#""$schema": "./tickpane-skin.schema.json""#));
    let skin = ok(EXAMPLE);
    assert_eq!(skin.author, "Tickpane");
    let every: BTreeSet<&str> = table()
        .values()
        .flat_map(|node| match node {
            Node::Entry(entry) => vec![entry],
            Node::Section(entries) => entries.values().collect(),
        })
        .flat_map(|entry| entry.vars.iter().map(String::as_str))
        .collect();
    let set: BTreeSet<&str> = skin.vars.keys().map(String::as_str).collect();
    assert_eq!(set, every);
}

#[test]
fn a_minimal_skin_has_only_the_required_fields() {
    let skin = ok(MINIMAL);
    assert_eq!((skin.name.as_str(), skin.author.as_str(), skin.version.as_str()), ("Mine", "Me", "1"));
    assert!(skin.vars.is_empty());
    assert_eq!(skin.description, None);
    // Each of the four is required.
    for missing in ["format", "name", "author", "version"] {
        let mut value: serde_json::Map<String, Value> = serde_json::from_str(MINIMAL).unwrap();
        value.remove(missing);
        let message = refused(&serde_json::to_string(&value).unwrap());
        assert!(message.starts_with(&format!("{missing}: is missing")), "{message}");
    }
}

#[test]
fn every_colour_form_is_read_and_written_as_rrggbbaa() {
    for (given, emitted) in [
        ("#abc", "#aabbccff"),
        ("#ABC8", "#aabbcc88"),
        ("#12aB9f", "#12ab9fff"),
        ("#12AB9F80", "#12ab9f80"),
        ("#000", "#000000ff"),
        ("#ffffff00", "#ffffff00"),
    ] {
        let skin = ok(&colour(&format!("\"{given}\"")));
        assert_eq!(skin.vars["--accent"], emitted, "{given}");
    }
    // A key that sets two variables sets both.
    let skin = ok(&with(r##""colors":{"menu":"#123"}"##));
    assert_eq!(skin.vars["--surface-menu"], "#112233ff");
    assert_eq!(skin.vars["--surface-popover"], "#112233ff");
}

#[test]
fn the_other_kinds_are_written_in_their_one_form() {
    let skin = ok(&with(
        r##""scheme":"light","glass":{"tint":"#0c1430","opacity":70},"font":{"family":"Segoe UI","size":12.5,"title":17},"shape":{"windowRadius":0},"spacing":{"padding":4.0}"##,
    ));
    assert_eq!(skin.vars["--color-scheme"], "light");
    assert_eq!(skin.vars["--solid"], "12, 20, 48");
    assert_eq!(skin.tint, Rgb { red: 12, green: 20, blue: 48 });
    assert_eq!(skin.glass, 70);
    assert_eq!(skin.vars["--font-skin"], "\"Segoe UI\"");
    assert_eq!(skin.vars["--text-size"], "12.5px");
    assert_eq!(skin.vars["--text-size-title"], "17px");
    assert_eq!(skin.vars["--radius-window"], "0px");
    assert_eq!(skin.vars["--window-padding"], "4px");
    let short = ok(&with(r##""glass":{"tint":"#fff"}"##));
    assert_eq!(short.vars["--solid"], "255, 255, 255");
    assert_eq!(short.glass, DEFAULT_GLASS);
}

#[test]
fn a_byte_order_mark_is_accepted_as_settings_json_accepts_it() {
    let mut bytes = b"\xEF\xBB\xBF".to_vec();
    bytes.extend_from_slice(MINIMAL.as_bytes());
    assert!(parse(&bytes).is_ok());
}

#[test]
fn text_fields_are_trimmed() {
    let skin = ok(r#"{"format":1,"name":"  Mine ","author":" Me","version":" 1.0.0-beta+2 ","description":" Nice. "}"#);
    assert_eq!((skin.name.as_str(), skin.author.as_str(), skin.version.as_str()), ("Mine", "Me", "1.0.0-beta+2"));
    assert_eq!(skin.description.as_deref(), Some("Nice."));
    // Names in other scripts are fine.
    assert_eq!(ok(r#"{"format":1,"name":"Ночь 夜","author":"Zoë","version":"1"}"#).name, "Ночь 夜");
}

// --- Hostile skins ----------------------------------------------------------

#[test]
fn markup_addresses_and_css_are_refused_in_text() {
    for (field, value) in [
        ("name", "<script>alert(1)</script>"),
        ("name", "a > b"),
        ("author", "javascript://x"),
        ("author", "see http://example.com"),
        ("description", "background: URL(x)"),
        ("description", "https://evil.example/skin"),
        ("name", "file:///C:/x"),
    ] {
        let message = refused(&with_field(field, value));
        assert!(message.starts_with(&format!("{field}: must not contain")), "{field}={value}: {message}");
    }
}

#[test]
fn hostile_colour_and_font_values_are_refused() {
    for value in [
        r#""javascript:alert(1)""#,
        r#""url(http://x)""#,
        r#""http://example.com/x.png""#,
        r#""expression(alert(1))""#,
        r##""#fff; background:url(x)""##,
        r##""#fff}body{display:none""##,
        r#""red""#,
        r#""rgb(1,2,3)""#,
        r#""var(--text)""#,
        r##""#12345""##,
        r##""#ggg""##,
        r##"" #fff""##,
        r##""#fff ""##,
        r##""＃fff""##,
    ] {
        let message = refused(&colour(value));
        assert!(message.starts_with("colors.accent: "), "{value}: {message}");
        assert!(message.contains("is not a colour. Use #rgb, #rgba, #rrggbb or #rrggbbaa."), "{message}");
    }
    // The glass tint takes no transparency.
    let message = refused(&with(r##""glass":{"tint":"#0c143080"}"##));
    assert!(message.starts_with("glass.tint: "), "{message}");

    for family in [
        "Segoe UI; color: red",
        "Segoe}UI",
        "Segoe UI\" ; x",
        "url(x)",
        "javascript:x",
        "http://x",
        "expression(1)",
        " Segoe",
        "Segoe ",
        "Segoe  UI",
        "",
        "-Segoe",
        "Ségoe",
        "Segoe\u{202E}UI",
        "Segoe\tUI",
    ] {
        let text = with(&format!(r#""font":{{"family":{}}}"#, serde_json::to_string(family).unwrap()));
        let message = refused(&text);
        assert!(message.starts_with("font.family: "), "{family:?}: {message}");
    }
    let message = refused(&with(&format!(r#""font":{{"family":"{}"}}"#, "A".repeat(49))));
    assert!(message.starts_with("font.family: "), "{message}");
    assert_eq!(ok(&with(&format!(r#""font":{{"family":"{}"}}"#, "A".repeat(48)))).vars["--font-skin"].len(), 50);
}

#[test]
fn a_bad_value_is_repeated_only_in_part() {
    let long = "#".to_string() + &"f".repeat(10_000);
    let message = refused(&colour(&format!("\"{long}\"")));
    assert!(message.len() < 200, "{message}");
    assert!(message.contains(&format!("\"#{}…\"", "f".repeat(39))), "{message}");
}

#[test]
fn very_long_text_is_refused() {
    for field in ["name", "author", "description", "version", "$schema"] {
        let message = refused(&with_field(field, &"a".repeat(10_000)));
        assert!(message.starts_with(&format!("{field}: ")), "{field}: {message}");
        assert!(message.len() < 300, "{message}");
    }
    let mut value: serde_json::Map<String, Value> = serde_json::from_str(MINIMAL).unwrap();
    value.insert("name".into(), Value::String("n".repeat(40)));
    assert!(parse(serde_json::to_string(&value).unwrap().as_bytes()).is_ok());
    value.insert("name".into(), Value::String("n".repeat(41)));
    assert!(parse(serde_json::to_string(&value).unwrap().as_bytes()).is_err());
}

#[test]
fn control_and_direction_characters_are_refused() {
    for character in ['\u{0}', '\u{7}', '\n', '\u{1B}', '\u{7F}', '\u{85}', '\u{202E}', '\u{2066}', '\u{2069}', '\u{200F}'] {
        let mut value: serde_json::Map<String, Value> = serde_json::from_str(MINIMAL).unwrap();
        value.insert("name".into(), Value::String(format!("Mi{character}ne")));
        let message = refused(&serde_json::to_string(&value).unwrap());
        assert!(message.starts_with("name: must not contain"), "{character:?}: {message}");
        // And a message never repeats them.
        let in_colour = colour(&serde_json::to_string(&format!("#ff{character}")).unwrap());
        let echoed = refused(&in_colour);
        assert!(!echoed.contains(character), "{character:?}: {echoed}");
    }
}

#[test]
fn wrong_types_and_null_are_refused() {
    for (text, start) in [
        (colour("12"), "colors.accent: 12 is not a colour"),
        (colour("true"), "colors.accent: true is not a colour"),
        (colour("[\"#fff\"]"), "colors.accent: a list is not a colour"),
        (colour("{\"value\":\"#fff\"}"), "colors.accent: an object is not a colour"),
        (colour("null"), "colors.accent: null is not allowed"),
        (with(r#""font":{"size":"13"}"#), "font.size: \"13\" is not allowed"),
        (with(r#""font":{"size":"13px"}"#), "font.size: \"13px\" is not allowed"),
        (with(r#""font":{"family":13}"#), "font.family: 13 is not a font name"),
        (with(r#""glass":{"opacity":"70"}"#), "glass.opacity: \"70\" is not allowed"),
        (with(r#""scheme":"Dark""#), "scheme: \"Dark\" is not a scheme"),
        (with(r#""scheme":null"#), "scheme: null is not allowed"),
        (with(r#""colors":null"#), "colors: null is not a section"),
        (with(r##""colors":"#fff""##), "colors: \"#fff\" is not a section"),
        (with(r##""colors":["#fff"]"##), "colors: a list is not a section"),
        (with(r#""shape":5"#), "shape: 5 is not a section"),
        (r#"{"format":"1","name":"Mine","author":"Me","version":"1"}"#.into(), "format: \"1\" is not a skin format"),
        (r#"{"format":1,"name":5,"author":"Me","version":"1"}"#.into(), "name: 5 is not text"),
        (r#"{"format":1,"name":null,"author":"Me","version":"1"}"#.into(), "name: null is not allowed"),
        (r#"{"format":1,"name":"Mine","author":["Me"],"version":"1"}"#.into(), "author: a list is not text"),
        (r#"{"format":1,"name":"Mine","author":"Me","version":1}"#.into(), "version: 1 is not text"),
        (with(r#""description":null"#), "description: null is not allowed"),
        (with(r#""$schema":{"x":1}"#), "$schema: an object is not text"),
    ] {
        let message = refused(&text);
        assert!(message.starts_with(start), "{text}\n{message}");
    }
}

#[test]
fn unknown_keys_are_refused_at_the_top_and_in_sections() {
    let message = refused(&with(r#""background":"url(x)""#));
    assert!(message.starts_with("background: a skin has no such setting."), "{message}");
    let message = refused(&with(r##""colors":{"background":"#fff"}"##));
    assert!(message.starts_with("colors.background: a skin has no such setting."), "{message}");
    let message = refused(&with(r#""glass":{"blur":10}"#));
    assert!(message.starts_with("glass.blur: "), "{message}");
    // A key from another section is not this section's.
    let message = refused(&with(r##""font":{"accent":"#fff"}"##));
    assert!(message.starts_with("font.accent: "), "{message}");
    // A hostile key is not repeated in full.
    let key = format!("<script>{}", "k".repeat(500));
    let message = refused(&with(&format!(r#""{key}":1"#)));
    assert!(message.len() < 120, "{message}");
    let message = refused(&with(&format!(r#""colors":{{"{key}":1}}"#)));
    assert!(message.len() < 120, "{message}");
}

#[test]
fn keys_given_twice_are_refused() {
    let message = refused(r#"{"format":1,"name":"Mine","name":"Other","author":"Me","version":"1"}"#);
    assert!(message.starts_with("name: is given twice."), "{message}");
    let message = refused(&with(r##""colors":{"accent":"#fff","accent":"#000"}"##));
    assert!(message.starts_with("colors.accent: is given twice."), "{message}");
    let message = refused(&with(r##""colors":{"text":"#fff"},"colors":{"text":"#000"}"##));
    assert!(message.starts_with("colors: is given twice."), "{message}");
}

#[test]
fn other_formats_are_refused() {
    let newer = refused(r#"{"format":2,"name":"Mine","author":"Me","version":"1"}"#);
    assert!(newer.starts_with("format: 2 is a newer skin format"), "{newer}");
    for format in ["0", "1.0", "-1", "1.5", "\"one\""] {
        let message = refused(&format!(r#"{{"format":{format},"name":"Mine","author":"Me","version":"1"}}"#));
        assert!(message.starts_with("format: "), "{format}: {message}");
    }
}

#[test]
fn numbers_out_of_range_or_too_precise_are_refused() {
    for (text, start) in [
        (with(r#""font":{"size":9.9}"#), "font.size: 9.9 is not allowed. Use a number from 10 to 18, with at most one decimal."),
        (with(r#""font":{"size":18.1}"#), "font.size: "),
        (with(r#""font":{"size":12.55}"#), "font.size: 12.55 is not allowed"),
        (with(r#""font":{"size":-13}"#), "font.size: "),
        (with(r#""font":{"size":1e30}"#), "font.size: "),
        (with(r#""spacing":{"padding":3}"#), "spacing.padding: "),
        (with(r#""shape":{"windowRadius":16.01}"#), "shape.windowRadius: "),
        (with(r#""glass":{"opacity":19}"#), "glass.opacity: 19 is not allowed. Use a whole number from 20 to 100."),
        (with(r#""glass":{"opacity":101}"#), "glass.opacity: "),
        (with(r#""glass":{"opacity":70.5}"#), "glass.opacity: "),
        (with(r#""glass":{"opacity":70.0}"#), "glass.opacity: "),
        (with(r#""glass":{"opacity":18446744073709551616}"#), "glass.opacity: "),
    ] {
        let message = refused(&text);
        assert!(message.starts_with(start), "{text}\n{message}");
    }
    // The ends of a range are in it.
    let skin = ok(&with(r#""font":{"size":10,"heading":24},"glass":{"opacity":100},"spacing":{"rowHeight":64}"#));
    assert_eq!(skin.vars["--text-size"], "10px");
    assert_eq!(skin.glass, 100);
    // Numbers JSON cannot hold as a double are not JSON this reader takes.
    let message = refused(&with(r#""font":{"size":1e309}"#));
    assert!(message.starts_with("The file is not valid JSON"), "{message}");
}

#[test]
fn several_problems_are_named_at_once_up_to_five() {
    let message = refused(&with(
        r##""colors":{"text":"red","accent":"blue","ok":1,"warn":null,"link":"x","linkHover":"y","hover":"z"}"##,
    ));
    assert_eq!(message.matches("colors.").count(), 5, "{message}");
    assert!(message.ends_with("And 2 more problems."), "{message}");
}

#[test]
fn files_that_are_not_skins_are_refused() {
    for (bytes, start) in [
        (b"".to_vec(), "The file is empty."),
        (b"  \r\n ".to_vec(), "The file is empty."),
        (b"\xEF\xBB\xBF".to_vec(), "The file is empty."),
        (vec![0xFF, 0xFE, b'{', b'}'], "The file is not UTF-8 text."),
        (b"{\"format\":1,\"name\":\"\xC3\x28\"}".to_vec(), "The file is not UTF-8 text."),
        (b"[1,2]".to_vec(), "The file must hold one JSON object"),
        (b"\"skin\"".to_vec(), "The file must hold one JSON object"),
        (b"null".to_vec(), "The file must hold one JSON object"),
        (b"{\"format\":1,".to_vec(), "The file is not valid JSON"),
        (b"{\"format\":1} trailing".to_vec(), "The file is not valid JSON"),
        (b"{'format':1}".to_vec(), "The file is not valid JSON"),
    ] {
        let message = parse(&bytes).unwrap_err().to_string();
        assert!(message.starts_with(start), "{:?}: {message}", String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn deep_nesting_is_refused() {
    let deep = format!("{}1{}", "[".repeat(10_000), "]".repeat(10_000));
    for text in [colour(&deep), with(&format!(r#""colors":{deep}"#)), deep.clone()] {
        let message = refused(&text);
        assert!(
            message.contains("nested too deeply")
                || message.starts_with(NOT_AN_OBJECT)
                || message.starts_with("colors: a list is not a section"),
            "{message}"
        );
    }
    let objects = format!("{}{}", r#"{"a":"#.repeat(5_000), "}".repeat(5_000));
    let message = refused(&with(&format!(r#""colors":{{"text":{objects}}}"#)));
    assert!(message.contains("nested too deeply"), "{message}");
}

#[test]
fn a_file_over_64_kib_is_refused_and_a_huge_one_is_not_read_in_full() {
    let folder = scratch("big");
    // Just over the limit, and otherwise a fine skin: padding in the description.
    let padding = " ".repeat(65 * 1024);
    let big = folder.join("big.tickpane-skin.json");
    fs::write(&big, MINIMAL.replace("{", &format!("{{{padding}"))).unwrap();
    assert!(read_file(&big).unwrap_err().to_string().contains("larger than 64 KiB"));
    assert!(parse(&fs::read(&big).unwrap()).is_err());

    // Exactly at the limit still reads.
    let at_limit = folder.join("limit.tickpane-skin.json");
    let fill = " ".repeat(MAX_BYTES as usize - MINIMAL.len());
    fs::write(&at_limit, format!("{MINIMAL}{fill}")).unwrap();
    assert!(parse(&read_file(&at_limit).unwrap()).is_ok());

    // 10 MB: refused after reading 64 KiB and one byte.
    let huge = folder.join("huge.tickpane-skin.json");
    let file = File::create(&huge).unwrap();
    file.set_len(10 * 1024 * 1024).unwrap();
    drop(file);
    let started = std::time::Instant::now();
    assert!(read_file(&huge).unwrap_err().to_string().contains("larger than 64 KiB"));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    // Listing it shows the problem without reading it either.
    let listed = list(&folder);
    let entry = listed.iter().find(|skin| skin.id == "installed:huge").unwrap();
    assert!(entry.problem.as_deref().unwrap().contains("larger than 64 KiB"));
    let _ = fs::remove_dir_all(&folder);
}

// --- What reaches the pages -------------------------------------------------

/// The one form each kind is emitted in, as the pages' strict checks expect.
fn emitted_form_is_right(kind: Kind, value: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit());
    match kind {
        Kind::Color => {
            value.len() == 9
                && value.starts_with('#')
                && value[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        Kind::Rgb => {
            let parts: Vec<&str> = value.split(", ").collect();
            parts.len() == 3 && parts.iter().all(|part| digits(part) && part.parse::<u16>().unwrap() <= 255)
        }
        Kind::Px => value.strip_suffix("px").is_some_and(|number| {
            let (whole, decimal) = number.split_once('.').unwrap_or((number, "0"));
            !whole.is_empty()
                && whole.bytes().all(|b| b.is_ascii_digit())
                && decimal.len() == 1
                && decimal.bytes().all(|b| b.is_ascii_digit())
                && !number.ends_with(".0")
        }),
        Kind::Font => value.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).is_some_and(is_font_name),
        Kind::Scheme => value == "dark" || value == "light",
        Kind::Percent => false,
    }
}

#[test]
fn emitted_variables_are_only_names_from_the_table_in_their_forms() {
    let kinds: BTreeMap<&str, Kind> = table()
        .values()
        .flat_map(|node| match node {
            Node::Entry(entry) => vec![entry],
            Node::Section(entries) => entries.values().collect(),
        })
        .flat_map(|entry| entry.vars.iter().map(move |var| (var.as_str(), entry.kind)))
        .collect();
    let mut skins: Vec<Skin> = BUILT_INS.iter().map(|(_, text)| ok(text)).collect();
    skins.push(ok(EXAMPLE));
    skins.push(ok(&with(r##""font":{"size":12.5,"smaller":11.5},"glass":{"tint":"#abc"},"colors":{"text":"#ABC"}"##)));
    for skin in skins {
        for (var, value) in &skin.vars {
            let kind = kinds.get(var.as_str()).unwrap_or_else(|| panic!("{var} is not in the table"));
            assert!(emitted_form_is_right(*kind, value), "{var}: {value}");
        }
    }
}

#[test]
fn the_schema_has_exactly_the_tables_keys() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    assert_eq!(schema["$schema"], "https://json-schema.org/draft/2020-12/schema");
    assert_eq!(schema["additionalProperties"], false);
    let properties = schema["properties"].as_object().unwrap();
    let top: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
    let mut expected: BTreeSet<&str> = ["$schema", "format", "name", "author", "version", "description"].into();
    expected.extend(table().keys().map(String::as_str));
    assert_eq!(top, expected);
    let required: BTreeSet<&str> = schema["required"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(required, ["format", "name", "author", "version"].into());
    for (key, node) in table() {
        if let Node::Section(entries) = node {
            let section = &properties[key];
            assert_eq!(section["additionalProperties"], false, "{key}");
            let keys: BTreeSet<&str> = section["properties"].as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(keys, entries.keys().map(String::as_str).collect(), "{key}");
            for (inner, entry) in entries {
                let property = &section["properties"][inner];
                if matches!(entry.kind, Kind::Px | Kind::Percent) {
                    assert_eq!(property["minimum"].as_f64(), Some(entry.min), "{key}.{inner}");
                    assert_eq!(property["maximum"].as_f64(), Some(entry.max), "{key}.{inner}");
                }
            }
        }
    }
}

#[test]
fn every_variable_in_the_table_is_defined_in_app_css() {
    let css = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/app.css")).unwrap();
    let root_start = css.find(":root {").expect("app.css has a :root block");
    let root = &css[root_start..root_start + css[root_start..].find("\n}").unwrap()];
    let mut missing = Vec::new();
    for node in table().values() {
        let entries: Vec<&Entry> = match node {
            Node::Entry(entry) => vec![entry],
            Node::Section(entries) => entries.values().collect(),
        };
        for var in entries.iter().flat_map(|entry| &entry.vars) {
            if var == "--font-skin" {
                // Deliberately not defined: app.css falls back with var(--font-skin, …).
                assert!(css.contains("var(--font-skin,"), "app.css must use var(--font-skin, …)");
                continue;
            }
            if !root.contains(&format!("\n  {var}:")) {
                missing.push(var.clone());
            }
        }
    }
    assert!(missing.is_empty(), "not defined in app.css :root: {missing:?}");
}

// --- Ids, the folder, the start ---------------------------------------------

#[test]
fn slugs_are_short_lowercase_and_never_empty() {
    for (name, expected) in [
        ("Midnight", "midnight"),
        ("High contrast", "high-contrast"),
        ("  Paper -- Light!! ", "paper-light"),
        ("Café Noir", "caf-noir"),
        ("夜", "skin"),
        ("---", "skin"),
        ("../../evil", "evil"),
        ("A1 b2_C3.d4", "a1-b2-c3-d4"),
    ] {
        assert_eq!(slug(name), expected, "{name}");
    }
    let long = slug(&"ab ".repeat(40));
    assert!(long.len() <= 40 && !long.ends_with('-'), "{long}");
    assert_eq!(slug(&format!("{}-x", "a".repeat(39))), "a".repeat(39));
}

#[test]
fn install_list_and_remove_in_a_folder() {
    let folder = scratch("install");
    let skins_dir = folder.join("skins");
    let source = folder.join("download.json");
    fs::write(&source, EXAMPLE).unwrap();

    let installed = install(&skins_dir, &source).unwrap();
    assert!(!installed.updated);
    assert_eq!(installed.skin.id, "installed:forest");
    assert_eq!(fs::read(skins_dir.join("forest.tickpane-skin.json")).unwrap(), EXAMPLE.as_bytes());
    // The same name again replaces it.
    assert!(install(&skins_dir, &source).unwrap().updated);

    // A broken file copied in by hand is listed with its problem; other files are not listed.
    fs::write(skins_dir.join("Broken One.tickpane-skin.json"), "{\"format\":1}").unwrap();
    fs::write(skins_dir.join("notes.txt"), "not a skin").unwrap();
    fs::create_dir_all(skins_dir.join("folder.tickpane-skin.json")).unwrap();
    let listed = list(&skins_dir);
    let ids: Vec<&str> = listed.iter().map(|skin| skin.id.as_str()).collect();
    assert_eq!(
        ids,
        ["builtin:default", "builtin:midnight", "builtin:paper", "builtin:contrast", "installed:Broken One", "installed:forest"]
    );
    assert!(listed[..4].iter().all(|skin| skin.built_in && skin.problem.is_none() && skin.vars.len() == skin.vars.len()));
    let broken = &listed[4];
    assert!(broken.problem.as_deref().unwrap().starts_with("name: is missing."), "{broken:?}");
    assert!(broken.vars.is_empty());
    assert_eq!(broken.name, "Broken One.tickpane-skin.json");
    assert!(!listed[5].vars.is_empty() && listed[5].problem.is_none());

    // Loading and removing go by the folder's own listing.
    assert_eq!(load(&skins_dir, "installed:forest").unwrap().name, "Forest");
    assert!(load(&skins_dir, "installed:../download").is_err());
    assert!(remove(&skins_dir, "installed:../download").is_err());
    assert!(source.exists());
    assert!(remove(&skins_dir, "builtin:paper").is_err());
    remove(&skins_dir, "installed:Broken One").unwrap();
    remove(&skins_dir, "installed:forest").unwrap();
    assert_eq!(list(&skins_dir).len(), 4);
    assert!(remove(&skins_dir, "installed:forest").is_err());

    // A file that does not pass changes nothing.
    fs::write(&source, colour(r#""red""#)).unwrap();
    assert!(install(&skins_dir, &source).is_err());
    assert!(!skins_dir.join("mine.tickpane-skin.json").exists());
    assert!(install(&skins_dir, Path::new("relative.json")).is_err());
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn at_most_a_hundred_files_are_looked_at() {
    let folder = scratch("many");
    for number in 0..105 {
        fs::write(folder.join(format!("s{number:03}.tickpane-skin.json")), MINIMAL).unwrap();
    }
    assert_eq!(list(&folder).len(), BUILT_INS.len() + MAX_FILES);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_broken_or_missing_skin_falls_back_to_default_with_a_notice() {
    let folder = scratch("start");
    let fine = start(&folder, "builtin:midnight");
    assert_eq!((fine.id.as_str(), fine.notice), ("builtin:midnight", None));

    let missing = start(&folder, "installed:gone");
    assert_eq!(missing.id, DEFAULT_ID);
    assert_eq!(missing.skin, default_skin());
    assert_eq!(
        missing.notice.as_deref(),
        Some("The skin \"gone.tickpane-skin.json\" could not be loaded (the file is missing). Tickpane is using Default.")
    );

    fs::write(folder.join("bad.tickpane-skin.json"), colour(r#""red""#)).unwrap();
    let broken = start(&folder, "installed:bad");
    assert_eq!(broken.id, DEFAULT_ID);
    let notice = broken.notice.unwrap();
    assert!(
        notice.starts_with("The skin \"bad.tickpane-skin.json\" could not be loaded (colors.accent: \"red\" is not a colour"),
        "{notice}"
    );
    assert!(notice.ends_with("). Tickpane is using Default."), "{notice}");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn plausible_ids() {
    for id in ["builtin:default", "builtin:paper", "installed:forest", "installed:Broken One"] {
        assert!(is_plausible_id(id), "{id}");
    }
    for id in ["builtin:ocean", "installed:", "installed:..", "installed:a/b", "installed:a\\b", "installed:c:x", "forest", ""] {
        assert!(!is_plausible_id(id), "{id}");
    }
}

#[test]
fn the_glass_is_the_skins_at_the_users_normal_opacity() {
    assert_eq!(effective_glass(60, 70), 70);
    assert_eq!(effective_glass(60, DEFAULT_GLASS), 60);
    assert_eq!(effective_glass(100, 60), 100);
    assert_eq!(effective_glass(100, 92), 100);
    assert_eq!(effective_glass(20, 20), 10);
    assert_eq!(effective_glass(20, 75), 25);
    assert_eq!(effective_glass(30, 75), 38);
    for user in 20..=100 {
        for skin in 20..=100 {
            assert!((10..=100).contains(&effective_glass(user, skin)));
        }
    }
}

#[test]
fn a_skin_named_like_a_windows_device_gets_a_file_name_windows_keeps() {
    for (name, expected) in [("NUL", "nul-skin"), ("con", "con-skin"), ("Aux", "aux-skin"), ("prn", "prn-skin"), ("COM1", "com1-skin"), ("lpt9", "lpt9-skin")] {
        assert_eq!(slug(name), expected, "{name}");
    }
    for (name, expected) in [("com0", "com0"), ("com10", "com10"), ("console", "console"), ("null", "null"), ("lpt", "lpt")] {
        assert_eq!(slug(name), expected, "{name}");
    }
    let folder = scratch("device");
    let source = folder.join("source.json");
    fs::write(&source, with_field("name", "nul")).unwrap();
    let installed = install(&folder.join("skins"), &source).unwrap();
    assert_eq!(installed.skin.id, "installed:nul-skin");
    assert!(folder.join("skins").join("nul-skin.tickpane-skin.json").is_file());
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_full_folder_refuses_a_new_skin_but_still_updates_one() {
    let folder = scratch("full");
    let skins = folder.join("skins");
    fs::create_dir_all(&skins).unwrap();
    for number in 0..MAX_FILES {
        fs::write(skins.join(format!("s{number:03}.tickpane-skin.json")), with_field("name", &format!("s{number:03}"))).unwrap();
    }
    let source = folder.join("new.json");
    fs::write(&source, with_field("name", "Brand new")).unwrap();
    let error = install(&skins, &source).unwrap_err().to_string();
    assert!(error.contains("already holds 100 skins"), "{error}");
    assert!(!skins.join("brand-new.tickpane-skin.json").exists());
    fs::write(&source, with_field("name", "s000")).unwrap();
    assert!(install(&skins, &source).unwrap().updated);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn another_skin_with_the_same_file_name_is_not_replaced() {
    let folder = scratch("collide");
    let skins = folder.join("skins");
    let source = folder.join("one.json");
    fs::write(&source, with_field("name", "Sea Breeze")).unwrap();
    install(&skins, &source).unwrap();
    fs::write(&source, with_field("name", "sea-breeze")).unwrap();
    let error = install(&skins, &source).unwrap_err().to_string();
    assert!(error.contains("Another skin, \"Sea Breeze\""), "{error}");
    assert_eq!(load(&skins, "installed:sea-breeze").unwrap().name, "Sea Breeze");
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn invisible_characters_are_refused_in_text() {
    for c in ['\u{AD}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{180E}', '\u{E0041}'] {
        let error = refused(&with_field("name", &format!("Mid{c}night")));
        assert!(error.contains("invisible characters"), "{:?}: {error}", c);
    }
}

#[test]
fn only_a_skin_that_is_missing_or_broken_forgets_the_choice() {
    let folder = scratch("reset");
    assert!(start(&folder, "installed:gone").reset);
    fs::write(folder.join("bad.tickpane-skin.json"), colour(r#""red""#)).unwrap();
    assert!(start(&folder, "installed:bad").reset);
    assert!(!start(&folder, "builtin:paper").reset);
    // A file that cannot be read (here a folder, which Windows refuses to open
    // as a file) is a passing problem, not a reason to forget the choice.
    let unreadable = read_file(&folder).unwrap_err();
    assert!(unreadable.transient, "{unreadable}");
    assert!(!read_file(&folder.join("gone.json")).unwrap_err().transient);
    let _ = fs::remove_dir_all(&folder);
}
