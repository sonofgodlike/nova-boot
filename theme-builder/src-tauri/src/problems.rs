//! Theme problems in plain words: what the window lists under the top bar.
//!
//! nova-render stops at the first wrong value and words it like serde ("invalid type: string
//! \"big\", expected u16 at line 3 column 5"). [`check`] lists every mistake in a hand-edited
//! `theme.json` at once, each as the field and a sentence ("menu.size: must be a text size from 8 to
//! 200, not \"big\""). It only words problems: whether a theme is valid is nova-render's answer.

use crate::preview::PreviewProblem;
use nova_render::motion::{EASINGS, MAX_COLUMNS, MAX_EFFECT_COLORS, MAX_ICON_SCALE, MAX_SPEED, MIN_SPEED};
use nova_render::theme::{parse_theme, validate, Problem, Theme, MAX_BUTTONS, MAX_FONTS, MAX_LABELS, MAX_TEXT, MIN_TEXT};
use serde_json::Value;

/// The theme the app starts every new theme from (model.ts `defaultTheme`, kept in sync by Vitest).
pub const DEFAULT_THEME: &str = include_str!("../../tests/fixtures/default-theme.json");

/// How many wrong values one check reports at most.
const MAX_PROBLEMS: usize = 64;

/// Parses and validates `json` as nova-render does; on failure, every problem in plain words.
pub fn check(json: &str) -> Result<Theme, Vec<PreviewProblem>> {
    let first = match parse_theme(json) {
        Ok(theme) => return Ok(theme),
        Err(problems) => problems,
    };
    let all = examine(json).1;
    // Should never happen: nova-render refused the theme, so the full check finds something too.
    Err(if all.is_empty() { first.into_iter().map(plain).collect() } else { all })
}

/// `json` as a theme the editor can open: unchanged when it is valid; otherwise with every wrong
/// value replaced by a stand-in, together with the problems found. Refused (with the problems) only
/// when it is not a JSON object at all.
pub fn repair(json: &str) -> Result<(String, Vec<PreviewProblem>), Vec<PreviewProblem>> {
    let first = match parse_theme(json) {
        Ok(_) => return Ok((json.to_string(), Vec::new())),
        Err(problems) => problems,
    };
    let (value, problems) = examine(json);
    let problems = if problems.is_empty() { first.into_iter().map(plain).collect() } else { problems };
    let Some(value) = value else { return Err(problems) };
    let repaired = format!("{}\n", serde_json::to_string_pretty(&value).expect("JSON values serialise"));
    // The stand-ins are checked by nova-render itself, as every theme is.
    match parse_theme(&repaired) {
        Ok(_) => Ok((repaired, problems)),
        Err(_) => Err(problems),
    }
}

/// A field of the theme, as `serde_path_to_error` names it.
#[derive(Debug, Clone, PartialEq)]
enum Key {
    Field(String),
    Index(usize),
}

fn path_string(keys: &[Key]) -> String {
    let mut out = String::new();
    for k in keys {
        match k {
            Key::Field(f) if out.is_empty() => out.push_str(f),
            Key::Field(f) => {
                out.push('.');
                out.push_str(f);
            }
            Key::Index(i) => out.push_str(&format!("[{i}]")),
        }
    }
    out
}

/// Every problem in `json`, and `json` repaired. Each wrong value is reported, then replaced with a
/// stand-in from the default theme so the check can go on to the next one; then nova-render's own
/// validation runs and what it finds is reported and repaired the same way. The repaired value is
/// `None` when the file is not a JSON object or a mistake has no stand-in.
fn examine(json: &str) -> (Option<Value>, Vec<PreviewProblem>) {
    let mut value: Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => return (None, vec![syntax_problem(&e)]),
    };
    if !value.is_object() {
        let message = format!("theme.json must hold one {{ }} group of settings, not {}", shown(&value));
        return (None, vec![PreviewProblem { path: String::new(), message }]);
    }
    let defaults = stand_in_defaults();
    let mut out: Vec<PreviewProblem> = Vec::new();
    // Wrong types and values, one at a time, until the theme deserialises.
    let mut theme = None;
    for _ in 0..MAX_PROBLEMS {
        let err = match serde_path_to_error::deserialize::<_, Theme>(&value) {
            Ok(t) => {
                theme = Some(t);
                break;
            }
            Err(e) => e,
        };
        let mut keys: Vec<Key> = Vec::new();
        for seg in err.path().iter() {
            match seg {
                serde_path_to_error::Segment::Map { key } => keys.push(Key::Field(key.clone())),
                serde_path_to_error::Segment::Seq { index } => keys.push(Key::Index(*index)),
                _ => {}
            }
        }
        let raw = err.inner().to_string();
        // "missing field `font`" is reported at the group it is missing from.
        if let Some(field) = between(&raw, "missing field `", "`") {
            keys.push(Key::Field(field.to_string()));
            out.push(PreviewProblem { path: path_string(&keys), message: "is missing".to_string() });
        } else {
            let found = get(&value, &keys).cloned().unwrap_or(Value::Null);
            out.push(PreviewProblem { path: path_string(&keys), message: wrong_value(&keys, &raw, &found) });
        }
        // A button or label with a wrong value is left out (the default theme has none to copy).
        if let [Key::Field(f), Key::Index(i), ..] = keys.as_slice() {
            if (f == "buttons" || f == "labels") && remove_at(&mut value, f, *i) {
                continue;
            }
        }
        let Some(stand_in) = stand_in(&defaults, &keys, &raw) else { return (None, out) };
        if !set(&mut value, &keys, stand_in) {
            return (None, out);
        }
    }
    let Some(mut theme) = theme else { return (None, out) };

    // Values already reported were replaced with stand-ins: leave out what they cause.
    let reported: Vec<String> = out.iter().map(|p| p.path.clone()).collect();
    let covered = |path: &str| {
        reported.iter().any(|r| r.is_empty() || path == r || path.starts_with(&format!("{r}.")) || path.starts_with(&format!("{r}[")))
    };
    out.extend(validate(&theme).into_iter().filter(|p| !covered(&p.path)).map(plain));

    // What validation finds, repaired one at a time (a repair can move others, like a removed font).
    for _ in 0..MAX_PROBLEMS {
        let Some(p) = validate(&theme).into_iter().next() else { return (Some(value), out) };
        if !fix(&mut value, &p.path, &defaults) {
            return (None, out);
        }
        match serde_json::from_value::<Theme>(value.clone()) {
            Ok(t) => theme = t,
            Err(_) => return (None, out),
        }
    }
    (None, out)
}

/// The default theme, with a live background's defaults (motion.rs) where it has none, so a wrong
/// value inside `background.effect` has a stand-in too.
fn stand_in_defaults() -> Value {
    let mut d: Value = serde_json::from_str(DEFAULT_THEME).expect("the default theme is valid JSON");
    if d["background"]["effect"].is_null() {
        d["background"]["effect"] = serde_json::json!({ "kind": "gradient", "speed": 100, "density": 50, "colors": [], "seed": 0 });
    }
    // The mouse pointer is optional in a theme, so the default theme has none; give a wrong one a stand-in.
    if d.get("pointer").is_none() {
        d["pointer"] = serde_json::json!({ "enabled": true, "style": "arrow", "color": "#ffffff", "size": 24, "image": null });
    }
    d
}

/// `menu.highlight.opacity` or `fonts[2].file` as keys.
fn parse_path(path: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    for part in path.split('.') {
        let mut pieces = part.split('[');
        if let Some(field) = pieces.next().filter(|f| !f.is_empty()) {
            keys.push(Key::Field(field.to_string()));
        }
        for index in pieces {
            if let Ok(i) = index.trim_end_matches(']').parse() {
                keys.push(Key::Index(i));
            }
        }
    }
    keys
}

/// Repairs the value at `path` that validation refused; false when it cannot.
fn fix(value: &mut Value, path: &str, defaults: &Value) -> bool {
    // An icon with an unknown class or a bad file name: no icon.
    if let Some(class) = path.strip_prefix("icons.") {
        return value["icons"].as_object_mut().is_some_and(|m| m.remove(class).is_some());
    }
    let keys = parse_path(path);
    match keys.as_slice() {
        // Too many fonts: the first ones are kept.
        [Key::Field(f)] if f == "fonts" => match value["fonts"].as_array_mut() {
            Some(a) if a.len() > MAX_FONTS => {
                a.truncate(MAX_FONTS);
                true
            }
            _ => false,
        },
        // A font with a bad file name: left out.
        [Key::Field(f), Key::Index(i), Key::Field(_)] if f == "fonts" => match value["fonts"].as_array_mut() {
            Some(a) if *i < a.len() => {
                a.remove(*i);
                true
            }
            _ => false,
        },
        // A font name that is not one of the theme's fonts: its first font, or the bundled one.
        [.., Key::Field(f)] if f == "font" => {
            let first = value["fonts"][0]["family"].as_str().map(str::to_string);
            let family = match first {
                Some(family) => family,
                None => {
                    value["fonts"] = defaults["fonts"].clone();
                    defaults["fonts"][0]["family"].as_str().unwrap_or_default().to_string()
                }
            };
            set(value, &keys, Value::from(family))
        }
        // Too many live background colours: the first ones are kept.
        [Key::Field(a), Key::Field(b), Key::Field(c)] if a == "background" && b == "effect" && c == "colors" => {
            match value["background"]["effect"]["colors"].as_array_mut() {
                Some(colors) if colors.len() > MAX_EFFECT_COLORS => {
                    colors.truncate(MAX_EFFECT_COLORS);
                    true
                }
                _ => false,
            }
        }
        // Too many buttons or labels: the first ones are kept.
        [Key::Field(f)] if f == "buttons" || f == "labels" => {
            let max = if f == "buttons" { MAX_BUTTONS } else { MAX_LABELS };
            match value[f.as_str()].as_array_mut() {
                Some(a) if a.len() > max => {
                    a.truncate(max);
                    true
                }
                _ => false,
            }
        }
        // Anything else wrong with a button or label: it is left out.
        [Key::Field(f), Key::Index(i), ..] if f == "buttons" || f == "labels" => remove_at(value, f, *i),
        // A background with a bad file name: the fallback colour.
        [Key::Field(a), Key::Field(b)] if a == "background" && b == "image" => set(value, &keys, Value::Null),
        // A pointer image with a bad file name: the drawn pointer instead.
        [Key::Field(a), Key::Field(b)] if a == "pointer" && b == "image" => set(value, &keys, Value::Null),
        _ => stand_in(defaults, &keys, "").is_some_and(|v| set(value, &keys, v)),
    }
}

/// Removes item `i` of the list `field`; false when there is none.
fn remove_at(value: &mut Value, field: &str, i: usize) -> bool {
    match value[field].as_array_mut() {
        Some(a) if i < a.len() => {
            a.remove(i);
            true
        }
        _ => false,
    }
}

/// The text between `start` and the next `end` in `s`.
fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = &s[s.find(start)? + start.len()..];
    Some(&rest[..rest.find(end)?])
}

fn get<'a>(v: &'a Value, keys: &[Key]) -> Option<&'a Value> {
    keys.iter().try_fold(v, |v, k| match k {
        Key::Field(f) => v.get(f),
        Key::Index(i) => v.get(i),
    })
}

/// Sets the value at `keys`, adding the last field if it is missing.
fn set(v: &mut Value, keys: &[Key], new: Value) -> bool {
    let Some((last, parents)) = keys.split_last() else {
        *v = new;
        return true;
    };
    let mut cur = v;
    for k in parents {
        let next = match k {
            Key::Field(f) => cur.get_mut(f),
            Key::Index(i) => cur.get_mut(*i),
        };
        let Some(next) = next else { return false };
        cur = next;
    }
    match (last, cur) {
        (Key::Field(f), Value::Object(m)) => {
            m.insert(f.clone(), new);
            true
        }
        (Key::Index(i), Value::Array(a)) if *i < a.len() => {
            a[*i] = new;
            true
        }
        _ => false,
    }
}

/// A valid value for `keys`: the default theme's value for the same kind of field (any font is
/// like the first, the menu panel like the highlight, the countdown and hint like the title), or one
/// of the type the error expected.
fn stand_in(defaults: &Value, keys: &[Key], raw: &str) -> Option<Value> {
    // A live background that is not a { } group at all: none.
    if let [Key::Field(a), Key::Field(b)] = keys {
        if a == "background" && b == "effect" {
            return Some(Value::Null);
        }
    }
    let mut like: Vec<Key> = Vec::new();
    for k in keys {
        let k = match k {
            Key::Index(_) => Key::Index(0),
            Key::Field(f) if f == "panel" && like == [Key::Field("menu".into())] => Key::Field("highlight".into()),
            Key::Field(f) if like.is_empty() && (f == "countdown" || f == "hint") => Key::Field("title".into()),
            k => k.clone(),
        };
        like.push(k);
    }
    if let Some(v) = get(defaults, &like) {
        return Some(v.clone());
    }
    if let Some(variants) = variants(raw) {
        return variants.first().map(|v| Value::from(v.as_str()));
    }
    if raw.starts_with("expected a colour") {
        return Some(Value::from("#000000"));
    }
    match expected(raw)? {
        "a string" => Some(Value::from("")),
        "a boolean" => Some(Value::from(false)),
        "f32" | "f64" => Some(Value::from(0.0)),
        e if e.starts_with('u') || e.starts_with('i') => Some(Value::from(0)),
        "a sequence" => Some(Value::Array(Vec::new())),
        "a map" => Some(Value::Object(Default::default())),
        _ => None,
    }
}

/// What serde expected: "u16" from "invalid type: string \"big\", expected u16".
fn expected(raw: &str) -> Option<&str> {
    let e = raw.rsplit_once(", expected ")?.1;
    Some(e.split(" at line ").next().unwrap_or(e))
}

/// The allowed names in "unknown variant `tile`, expected one of `fill`, `fit`".
fn variants(raw: &str) -> Option<Vec<String>> {
    let list = raw.strip_prefix("unknown variant ")?.split_once("expected ")?.1;
    Some(list.split('`').skip(1).step_by(2).map(str::to_string).collect())
}

/// A JSON value as the user wrote it, kept short.
fn shown(v: &Value) -> String {
    let s = match v {
        Value::Object(_) => return "a { } group".to_string(),
        Value::Array(_) => return "a [ ] list".to_string(),
        v => v.to_string(),
    };
    if s.chars().count() > 40 {
        format!("{}…", s.chars().take(40).collect::<String>())
    } else {
        s
    }
}

/// What a field must be, by its name, then by the type serde expected.
fn wrong_value(keys: &[Key], raw: &str, found: &Value) -> String {
    let field = match keys.last() {
        Some(Key::Field(f)) => f.as_str(),
        _ => "",
    };
    let parent = match keys.len().checked_sub(2).map(|i| &keys[i]) {
        Some(Key::Field(f)) => f.as_str(),
        _ => "",
    };
    let not = shown(found);
    if let Some(variants) = variants(raw) {
        let given = between(raw, "unknown variant `", "`").unwrap_or_default();
        return format!("must be one of: {} (not \"{given}\")", variants.join(", "));
    }
    if raw.starts_with("expected a colour") {
        return format!("must be a colour like #rrggbb, not {not}");
    }
    if raw.starts_with("expected an easing name") {
        let names: Vec<&str> = EASINGS.iter().map(|(n, _)| *n).collect();
        return format!("must be one of: {}, or cubic-bezier(x1,y1,x2,y2), not {not}", names.join(", "));
    }
    let need = match (parent, field) {
        (_, "speed") => format!("a percentage from {MIN_SPEED} to {MAX_SPEED}"),
        ("effect", "density") => "a number from 1 to 100".to_string(),
        ("effect", "colors") => format!("a [ ] list of at most {MAX_EFFECT_COLORS} colours"),
        ("effect", "seed") => "a whole number, 0 or more".to_string(),
        ("idle", "amount") => "a number from 0 to 100".to_string(),
        ("selected", "icon_scale") => format!("a percentage from 100 to {MAX_ICON_SCALE}"),
        (_, "duration_ms" | "stagger_ms" | "period_ms") => "a whole number of milliseconds".to_string(),
        ("menu", "columns") => format!("a number from 1 to {MAX_COLUMNS}"),
        (_, "opacity" | "dim") => "a number from 0 to 100".to_string(),
        (_, "size") => format!("a text size from {MIN_TEXT} to {MAX_TEXT}"),
        ("", "version") => "1".to_string(),
        (_, "color" | "selected_color") => "a colour like #rrggbb".to_string(),
        ("", "animation") | ("background", "effect") => "a { } group of settings".to_string(),
        ("fonts" | "", "family") => "a font name in quotes".to_string(),
        (_, "file" | "image") | ("icons", _) => "a file name in quotes".to_string(),
        (_, "x" | "y" | "w" | "h") => "a { } group of settings".to_string(),
        _ => match expected(raw).unwrap_or_default() {
            "u8" => "a whole number from 0 to 255".to_string(),
            "u16" => "a whole number from 0 to 65535".to_string(),
            "u32" | "u64" => "a whole number, 0 or more".to_string(),
            "i32" | "i64" => "a whole number".to_string(),
            "f32" | "f64" => "a number".to_string(),
            "a string" => "text in quotes".to_string(),
            "a boolean" => "true or false".to_string(),
            "a sequence" => "a [ ] list".to_string(),
            _ => "a { } group of settings".to_string(),
        },
    };
    format!("must be {need}, not {not}")
}

/// Where `theme.json` stops being JSON.
fn syntax_problem(e: &serde_json::Error) -> PreviewProblem {
    let raw = e.to_string();
    let raw = raw.split(" at line ").next().unwrap_or(&raw);
    let what = if raw.starts_with("EOF while parsing") {
        "the file ends too early".to_string()
    } else if raw == "trailing characters" {
        "there is more text after the last }".to_string()
    } else if raw == "expected value" {
        "a value is missing or misspelt".to_string()
    } else if raw == "trailing comma" {
        "a comma before } or ] must go".to_string()
    } else {
        raw.replace('`', "\"")
    };
    let message = if e.line() <= 1 && e.column() == 0 {
        format!("theme.json is not valid JSON: {what}")
    } else {
        format!("theme.json is not valid JSON: {what} (line {}, column {})", e.line(), e.column())
    };
    PreviewProblem { path: String::new(), message }
}

/// nova-render's validation and asset messages, reworded where they read like code.
pub fn plain(p: Problem) -> PreviewProblem {
    let m = p.message;
    let message = if let Some((v, range)) = m.split_once(" is out of range, expected ") {
        let (lo, hi) = range.split_once('-').unwrap_or((range, ""));
        format!("must be a number from {lo} to {hi}, not {v}")
    } else if let Some(v) = m.strip_prefix("unsupported version ") {
        format!("must be 1, not {}", v.split(',').next().unwrap_or(v))
    } else if let Some(name) = between(&m, "font \"", "\" is not listed in fonts") {
        format!("font \"{name}\" is not one of the theme's fonts")
    } else if m == "must be a finite number" {
        "is too large a number".to_string()
    } else if let (true, Some(name)) = (m.starts_with("cannot load image \""), between(&m, "cannot load image \"", "\": ")) {
        let why = m.split_once("\": ").map(|x| x.1).unwrap_or_default();
        if why.starts_with("image is ") || why.starts_with("file is ") {
            format!("image \"{name}\" cannot be used: {why}")
        } else {
            format!("image \"{name}\" is damaged or not a PNG or JPEG file")
        }
    } else if let Some(name) = between(&m, "cannot load font \"", "\"") {
        format!("font \"{name}\" is damaged or not a TrueType or OpenType font")
    } else {
        m
    };
    PreviewProblem { path: p.path, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn default_theme() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/default-theme.json")).unwrap()
    }

    fn problems(v: &Value) -> Vec<(String, String)> {
        check(&v.to_string()).unwrap_err().into_iter().map(|p| (p.path, p.message)).collect()
    }

    fn assert_plain(ps: &[(String, String)]) {
        for (path, message) in ps {
            for raw in ["invalid type", "invalid value", "expected u", "expected i", "expected f", "`", " at line ", "struct "] {
                assert!(!message.contains(raw), "{path}: {message} still has {raw:?}");
            }
        }
    }

    #[test]
    fn valid_theme_passes() {
        assert!(check(&default_theme().to_string()).is_ok());
    }

    #[test]
    fn opacity_500_in_plain_words() {
        let mut v = default_theme();
        v["menu"]["highlight"]["opacity"] = json!(500);
        assert_eq!(problems(&v), [("menu.highlight.opacity".into(), "must be a number from 0 to 100, not 500".into())]);
    }

    /// Review Focus 3: a theme.json edited by hand with every kind of mistake at once gets one plain
    /// message for each, and nothing panics.
    #[test]
    fn hand_edited_theme_lists_every_mistake_in_plain_words() {
        let mut v = default_theme();
        v["menu"]["size"] = json!("big");
        v["menu"]["item_height"] = json!(-5);
        v["menu"]["highlight"]["opacity"] = json!(500);
        v["menu"]["color"] = json!("red");
        v["background"]["fit"] = json!("tile");
        v["menu"]["show_icons"] = json!(1);
        v["title"].as_object_mut().unwrap().remove("font");
        v["countdown"]["font"] = json!("Nope");
        v["background"]["dim"] = json!(101);
        let ps = problems(&v);
        assert_plain(&ps);
        let want: Vec<(String, String)> = [
            ("background.fit", "must be one of: fill, fit, stretch, center (not \"tile\")"),
            ("menu.item_height", "must be a whole number from 0 to 65535, not -5"),
            ("menu.size", "must be a text size from 8 to 200, not \"big\""),
            ("menu.color", "must be a colour like #rrggbb, not \"red\""),
            ("menu.highlight.opacity", "must be a number from 0 to 100, not 500"),
            ("menu.show_icons", "must be true or false, not 1"),
            ("title.font", "is missing"),
            ("background.dim", "must be a number from 0 to 100, not 101"),
            ("countdown.font", "font \"Nope\" is not one of the theme's fonts"),
        ]
        .map(|(p, m)| (p.to_string(), m.to_string()))
        .into();
        // serde_json may keep object fields in any order, so the order of the list is not checked.
        let mut ps = ps;
        let mut want = want;
        ps.sort();
        want.sort();
        assert_eq!(ps, want);
    }

    #[test]
    fn broken_json_says_where() {
        let ps = check("{\n  \"version\": 1,\n  \"menu\": {\n}").unwrap_err();
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].path, "");
        assert!(ps[0].message.starts_with("theme.json is not valid JSON"), "{}", ps[0].message);
        assert!(ps[0].message.contains("ends too early (line 4"), "{}", ps[0].message);
        for bad in ["", "[]", "5", "null"] {
            let ps = check(bad).unwrap_err();
            assert_eq!(ps.len(), 1, "{bad:?}");
            assert_plain(&[(ps[0].path.clone(), ps[0].message.clone())]);
        }
    }

    #[test]
    fn wrong_kinds_of_values() {
        let cases = [
            (json!({"pct": "a", "px": 0}), "menu.rect.x.pct", "must be a number, not \"a\""),
            (json!({"pct": 1, "px": 1.5}), "menu.rect.x.px", "must be a whole number, not 1.5"),
            (json!(7), "menu.rect.x", "must be a { } group of settings, not 7"),
        ];
        for (x, path, message) in cases {
            let mut v = default_theme();
            v["menu"]["rect"]["x"] = x;
            assert_eq!(problems(&v), [(path.to_string(), message.to_string())]);
        }
        let mut v = default_theme();
        v["version"] = json!(2);
        assert_eq!(problems(&v), [("version".to_string(), "must be 1, not 2".to_string())]);
        let mut v = default_theme();
        v["fonts"] = json!("DejaVuSans.ttf");
        let ps = problems(&v);
        assert_eq!(ps[0], ("fonts".to_string(), "must be a [ ] list, not \"DejaVuSans.ttf\"".to_string()));
        assert_plain(&ps);
        let mut v = default_theme();
        v["icons"] = json!({ "windows": 5, "beos": "b.png" });
        let ps = problems(&v);
        assert_eq!(ps[0], ("icons.windows".to_string(), "must be a file name in quotes, not 5".to_string()));
        assert!(ps.iter().any(|(p, _)| p == "icons.beos"));
        assert_plain(&ps);
    }

    /// The 9-mistake theme from above.
    fn nine_mistakes() -> Value {
        let mut v = default_theme();
        v["menu"]["size"] = json!("big");
        v["menu"]["item_height"] = json!(-5);
        v["menu"]["highlight"]["opacity"] = json!(500);
        v["menu"]["color"] = json!("red");
        v["background"]["fit"] = json!("tile");
        v["menu"]["show_icons"] = json!(1);
        v["title"].as_object_mut().unwrap().remove("font");
        v["countdown"]["font"] = json!("Nope");
        v["background"]["dim"] = json!(101);
        v
    }

    #[test]
    fn repair_gives_a_valid_theme_and_every_problem() {
        let (json, ps) = repair(&nine_mistakes().to_string()).unwrap();
        assert_eq!(ps.len(), 9, "{ps:?}");
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("repaired theme is not valid: {p:?}"));
        assert_eq!(t.menu.highlight.opacity, 100);
        assert_eq!(t.background.dim, 0);
        assert_eq!(t.countdown.unwrap().font, "DejaVu Sans");
        // Values that were fine are kept.
        assert_eq!(t.menu.rect.x.pct, 30.0);
    }

    #[test]
    fn broken_buttons_and_labels_are_left_out() {
        let mut v = default_theme();
        let rect = json!({ "x": {"pct": 0.0, "px": 0}, "y": {"pct": 0.0, "px": 0}, "w": {"pct": 0.0, "px": 40}, "h": {"pct": 0.0, "px": 40} });
        let b = json!({ "color": "#000000", "opacity": 50, "radius": 4, "padding": 4 });
        let font = v["menu"]["font"].clone();
        let good = json!({ "rect": rect, "text": "Off", "font": font, "size": 16, "color": "#ffffff", "box": b, "focus_color": "#000000", "focus_box": b, "action": { "kind": "poweroff" } });
        let mut bad_image = good.clone();
        bad_image["image"] = json!("../x.png");
        let mut bad_type = good.clone();
        bad_type["size"] = json!("big");
        let mut unknown_font = good.clone();
        unknown_font["font"] = json!("Nope");
        v["buttons"] = json!([bad_type, good.clone(), bad_image, unknown_font]);
        v["labels"] = (0..20).map(|_| json!({ "rect": rect, "text": "{time}", "font": font, "size": 16, "color": "#ffffff", "align": "left" })).collect();
        let (json, ps) = repair(&v.to_string()).unwrap();
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("repaired theme is not valid: {p:?}"));
        assert_eq!(t.buttons.len(), 2, "{ps:?}");
        assert_eq!(t.buttons[1].font, t.fonts[0].family);
        assert_eq!(t.labels.len(), nova_render::theme::MAX_LABELS);
        let paths: Vec<&str> = ps.iter().map(|p| p.path.as_str()).collect();
        for p in ["buttons[0].size", "labels"] {
            assert!(paths.contains(&p), "{p} missing from {paths:?}");
        }
    }

    #[test]
    fn repair_fixes_what_validation_finds() {
        let mut v = default_theme();
        v["version"] = json!(3);
        v["icons"] = json!({ "beos": "b.png", "windows": "../w.png", "reboot": "CON.png", "linux": "l.png" });
        v["background"]["image"] = json!("C:\\bg.png");
        v["menu"]["rect"]["w"]["pct"] = json!(1e50);
        let fonts: Vec<Value> = (0..10).map(|i| json!({ "file": format!("f{i}.ttf"), "family": format!("F{i}") })).collect();
        v["fonts"] = fonts.into();
        v["menu"]["font"] = json!("F9");
        let (json, ps) = repair(&v.to_string()).unwrap();
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("repaired theme is not valid: {p:?}"));
        assert_eq!(t.version, 1);
        assert_eq!(t.icons.keys().collect::<Vec<_>>(), ["linux"]);
        assert!(t.background.image.is_none());
        assert_eq!(t.fonts.len(), 8);
        assert!(t.fonts.iter().any(|f| f.family == t.menu.font));
        let paths: Vec<&str> = ps.iter().map(|p| p.path.as_str()).collect();
        for p in ["version", "icons.beos", "icons.windows", "icons.reboot", "background.image", "menu.rect.w", "fonts"] {
            assert!(paths.contains(&p), "{p} missing from {paths:?}");
        }
    }

    #[test]
    fn repair_refuses_only_without_a_value() {
        let valid = default_theme().to_string();
        assert_eq!(repair(&valid).unwrap(), (valid.clone(), Vec::new()));
        for bad in ["{ not json", "", "[]", "5", "null"] {
            let ps = repair(bad).unwrap_err();
            assert_eq!(ps.len(), 1, "{bad:?}");
        }
        // No fonts at all: the bundled one is put back so the text can be drawn.
        let mut v = default_theme();
        v["fonts"] = json!([]);
        let (json, ps) = repair(&v.to_string()).unwrap();
        assert!(!ps.is_empty());
        assert_eq!(parse_theme(&json).unwrap().fonts[0].family, "DejaVu Sans");
    }

    /// Lots of mistakes, even nested ones where the default theme has nothing to fill in, end
    /// with a list, never a hang or a panic.
    #[test]
    fn many_mistakes_end() {
        let mut v = default_theme();
        v["menu"]["panel"] = json!({ "color": 1, "opacity": "x", "radius": -1 });
        v["hint"] = json!({ "text": 5 });
        v["fonts"] = json!([{ "file": 1 }, 2, { "family": "A" }]);
        let ps = problems(&v);
        assert!(!ps.is_empty());
        assert_plain(&ps);
        assert!(ps.iter().any(|(p, m)| p == "menu.panel.padding" && m == "is missing"), "{ps:?}");
    }

    /// A theme written before animations has none of their fields: valid, as nova-render reads it.
    #[test]
    fn theme_without_motion_fields_passes() {
        let mut v = default_theme();
        v.as_object_mut().unwrap().remove("animation");
        v["background"].as_object_mut().unwrap().remove("effect");
        v["menu"].as_object_mut().unwrap().remove("highlight_style");
        v["menu"].as_object_mut().unwrap().remove("columns");
        assert!(check(&v.to_string()).is_ok());
        assert_eq!(repair(&v.to_string()).unwrap().1, []);
    }

    /// Every new setting, wrong, gets a plain message and a stand-in that nova-render accepts.
    #[test]
    fn motion_mistakes_in_plain_words_and_repaired() {
        let mut v = default_theme();
        v["animation"]["speed"] = json!(10);
        v["animation"]["entrance"]["style"] = json!("spin");
        v["animation"]["entrance"]["easing"] = json!("bouncy");
        v["animation"]["highlight"]["duration_ms"] = json!(-1);
        v["animation"]["selected"]["icon_scale"] = json!(300);
        v["animation"]["idle"]["period_ms"] = json!(50);
        v["animation"]["exit"]["easing"] = json!("cubic-bezier(2,0,1,1)");
        v["menu"]["highlight_style"] = json!("sparkle");
        v["menu"]["columns"] = json!(0);
        v["background"]["effect"] = json!({ "kind": "fire", "speed": 1000, "density": "lots", "colors": ["#ffffff", "#ffffff", "#ffffff", "#ffffff", "#ffffff"] });
        let ps = problems(&v);
        assert_plain(&ps);
        let get = |path: &str| ps.iter().find(|(p, _)| p == path).map(|(_, m)| m.as_str()).unwrap_or_else(|| panic!("{path} missing from {ps:?}"));
        assert_eq!(get("animation.speed"), "must be a number from 25 to 400, not 10");
        assert_eq!(get("animation.entrance.style"), "must be one of: none, fade, rise, slide (not \"spin\")");
        assert!(get("animation.entrance.easing").starts_with("must be one of: linear, ease, "), "{}", get("animation.entrance.easing"));
        assert!(get("animation.entrance.easing").ends_with("or cubic-bezier(x1,y1,x2,y2), not \"bouncy\""));
        assert!(get("animation.exit.easing").ends_with("not \"cubic-bezier(2,0,1,1)\""));
        assert_eq!(get("animation.highlight.duration_ms"), "must be a whole number of milliseconds, not -1");
        assert_eq!(get("animation.selected.icon_scale"), "must be a number from 100 to 200, not 300");
        assert_eq!(get("animation.idle.period_ms"), "must be a number from 200 to 65535, not 50");
        assert_eq!(get("menu.highlight_style"), "must be one of: fill, outline, underline, bar, glow, pill, pop, shine, bounce (not \"sparkle\")");
        assert_eq!(get("menu.columns"), "must be a number from 1 to 16, not 0");
        assert_eq!(get("background.effect.kind"), "must be one of: gradient, starfield, matrix, snow (not \"fire\")");
        assert_eq!(get("background.effect.density"), "must be a number from 1 to 100, not \"lots\"");
        assert_eq!(get("background.effect.speed"), "must be a number from 25 to 400, not 1000");
        assert_eq!(get("background.effect.colors"), "5 colours, at most 4 allowed");

        let (json, _) = repair(&v.to_string()).unwrap();
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("repaired theme is not valid: {p:?}"));
        let a = &t.animation;
        assert_eq!((a.speed, a.selected.icon_scale, a.idle.period_ms, t.menu.columns), (100, 100, 2400, 4));
        let e = t.background.effect.unwrap();
        assert_eq!((e.speed, e.density, e.colors.len()), (100, 50, 4));
    }

    /// A wrong pointer setting gets a message and is repaired; a theme without one is fine.
    #[test]
    fn pointer_mistakes_are_reported_and_repaired() {
        let mut v = default_theme();
        v.as_object_mut().unwrap().remove("pointer");
        assert!(check(&v.to_string()).is_ok(), "an older theme without a pointer is fine");
        let mut v = default_theme();
        v["pointer"] = json!({ "enabled": true, "style": "hand", "color": "#ffffff", "size": 500, "image": "../x.png" });
        let ps = problems(&v);
        assert_plain(&ps);
        for path in ["pointer.style", "pointer.size", "pointer.image"] {
            assert!(ps.iter().any(|(p, _)| p == path), "{path} missing from {ps:?}");
        }
        let (json, _) = repair(&v.to_string()).unwrap();
        let t = parse_theme(&json).unwrap_or_else(|p| panic!("repaired theme is not valid: {p:?}"));
        assert_eq!((t.pointer.size, t.pointer.image), (24, None));
        let mut v = default_theme();
        v["pointer"] = json!({ "enabled": "yes", "color": "#ffffff", "size": "big" });
        assert!(parse_theme(&repair(&v.to_string()).unwrap().0).is_ok());
    }

    #[test]
    fn effect_that_is_not_a_group_is_dropped() {
        let mut v = default_theme();
        v["background"]["effect"] = json!("snow");
        let ps = problems(&v);
        assert_eq!(ps, [("background.effect".to_string(), "must be a { } group of settings, not \"snow\"".to_string())]);
        let (json, _) = repair(&v.to_string()).unwrap();
        assert!(parse_theme(&json).unwrap().background.effect.is_none());
        let mut v = default_theme();
        v["background"]["effect"] = json!({ "speed": 100 });
        assert_eq!(problems(&v), [("background.effect.kind".to_string(), "is missing".to_string())]);
        assert!(parse_theme(&repair(&v.to_string()).unwrap().0).is_ok());
        let mut v = default_theme();
        v["animation"] = json!(5);
        assert_eq!(problems(&v), [("animation".to_string(), "must be a { } group of settings, not 5".to_string())]);
        assert!(parse_theme(&repair(&v.to_string()).unwrap().0).is_ok());
    }
}
