//! Importing design tokens from Figma: its variables, as the Figma REST API returns them
//! (`GET /v1/files/:key/variables/local`, which variable export plugins also write), and
//! the Design Tokens Community Group JSON that Figma's own "Export modes" writes, one
//! `*.tokens.json` file per collection mode. Collections, modes, variables of the four
//! kinds and aliases between variables become the Design Tokens view's.

use std::collections::HashMap;

use serde_json::Value as Json;

use crate::design_tokens::{Collection, TokenKind, TokenSet, Variable};

/// `name` made into a variable or mode name: words joined by `_`, starting with a letter.
fn variable_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_string();
    let mut out = if out.starts_with(|c: char| c.is_ascii_alphabetic()) {
        out
    } else {
        format!("v{out}")
    };
    // QML properties start with a lower-case letter.
    if let Some(first) = out.get(0..1) {
        out.replace_range(0..1, &first.to_ascii_lowercase());
    }
    out
}

/// `name` made into a collection name, which becomes a QML type and so starts upper-case.
fn collection_name(name: &str) -> String {
    let words: String = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            let first = chars.next().unwrap().to_ascii_uppercase();
            std::iter::once(first).chain(chars).collect::<String>()
        })
        .collect();
    if words.starts_with(|c: char| c.is_ascii_alphabetic()) {
        words
    } else {
        format!("Tokens{words}")
    }
}

fn mode_name(name: &str) -> String {
    collection_name(name)
}

fn hex(value: f64) -> String {
    format!("{:02x}", (value.clamp(0., 1.) * 255.).round() as u8)
}

/// A Figma `{r, g, b, a}` color with components from 0 to 1.
fn rgba_color(value: &Json) -> Option<String> {
    let part = |k: &str| value.get(k).and_then(Json::as_f64);
    let (r, g, b) = (part("r")?, part("g")?, part("b")?);
    let a = part("a").unwrap_or(1.);
    Some(if a < 1. {
        format!("#{}{}{}{}", hex(a), hex(r), hex(g), hex(b))
    } else {
        format!("#{}{}{}", hex(r), hex(g), hex(b))
    })
}

fn number_text(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let text = format!("{n:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Unique names: a second `primary` becomes `primary_2`.
fn unique(name: String, taken: &mut Vec<String>) -> String {
    let mut candidate = name.clone();
    let mut n = 2;
    while taken.contains(&candidate) {
        candidate = format!("{name}_{n}");
        n += 1;
    }
    taken.push(candidate.clone());
    candidate
}

/// Reads Figma's REST API variables: `{"meta": {"variableCollections": {...},
/// "variables": {...}}}`, or the same two maps at the top level.
pub fn read_figma_variables(json: &Json) -> Option<Vec<Collection>> {
    let meta = json.get("meta").unwrap_or(json);
    let collections = meta.get("variableCollections")?.as_object()?;
    let variables = meta.get("variables")?.as_object()?;
    // Collections in the file's order, each with its mode ids.
    let mut out: Vec<Collection> = Vec::new();
    let mut by_id: HashMap<&str, (usize, Vec<String>)> = HashMap::new();
    let mut collection_names = Vec::new();
    for (id, c) in collections {
        if c.get("remote").and_then(Json::as_bool) == Some(true) {
            continue;
        }
        let name = unique(
            collection_name(c.get("name").and_then(Json::as_str).unwrap_or("Collection")),
            &mut collection_names,
        );
        let modes = c
            .get("modes")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
        let mut mode_ids = Vec::new();
        let mut mode_names = Vec::new();
        for m in &modes {
            mode_ids.push(
                m.get("modeId")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
            unique(
                mode_name(m.get("name").and_then(Json::as_str).unwrap_or("Mode")),
                &mut mode_names,
            );
        }
        if mode_names.is_empty() {
            mode_names.push("Default".into());
            mode_ids.push(String::new());
        }
        let default = c.get("defaultModeId").and_then(Json::as_str);
        let active = mode_ids
            .iter()
            .position(|m| Some(m.as_str()) == default)
            .unwrap_or(0);
        by_id.insert(id.as_str(), (out.len(), mode_ids));
        out.push(Collection {
            name,
            modes: mode_names,
            active,
            variables: Vec::new(),
        });
    }
    // Variables, keeping their ids so aliases can name them by path.
    let mut paths: HashMap<&str, String> = HashMap::new();
    let mut pending: Vec<(usize, usize, &serde_json::Map<String, Json>)> = Vec::new();
    let mut taken: HashMap<usize, Vec<String>> = HashMap::new();
    for (id, v) in variables {
        let Some(&(ci, _)) = v
            .get("variableCollectionId")
            .and_then(Json::as_str)
            .and_then(|c| by_id.get(c))
        else {
            continue;
        };
        let kind = match v.get("resolvedType").and_then(Json::as_str) {
            Some("COLOR") => TokenKind::Color,
            Some("FLOAT") => TokenKind::Number,
            Some("STRING") => TokenKind::String,
            Some("BOOLEAN") => TokenKind::Flag,
            _ => continue,
        };
        let name = unique(
            variable_name(v.get("name").and_then(Json::as_str).unwrap_or("variable")),
            taken.entry(ci).or_default(),
        );
        let collection = &mut out[ci];
        paths.insert(
            id.as_str(),
            format!("{}.{}.{}", collection.name, kind.category(), name),
        );
        collection.variables.push(Variable {
            name,
            kind,
            values: Vec::new(),
        });
        let Some(values) = v.get("valuesByMode").and_then(Json::as_object) else {
            continue;
        };
        pending.push((ci, collection.variables.len() - 1, values));
    }
    for (ci, vi, values) in pending {
        let mode_ids = &by_id.values().find(|(i, _)| *i == ci).unwrap().1;
        let kind = out[ci].variables[vi].kind;
        let texts: Vec<String> = mode_ids
            .iter()
            .map(|mode| {
                let value = values.get(mode).or_else(|| values.values().next());
                value
                    .and_then(|value| {
                        if value.get("type").and_then(Json::as_str) == Some("VARIABLE_ALIAS") {
                            return value
                                .get("id")
                                .and_then(Json::as_str)
                                .and_then(|id| paths.get(id).cloned());
                        }
                        match kind {
                            TokenKind::Color => rgba_color(value),
                            TokenKind::Number => value.as_f64().map(number_text),
                            TokenKind::String => value.as_str().map(str::to_string),
                            TokenKind::Flag => value.as_bool().map(|b| b.to_string()),
                        }
                    })
                    .unwrap_or_else(|| kind.default_value().to_string())
            })
            .collect();
        out[ci].variables[vi].values = texts;
    }
    Some(out)
}

/// A DTCG token's kind, from its `$type` or, without one, its value.
fn dtcg_kind(ty: Option<&str>, value: &Json) -> Option<TokenKind> {
    Some(match ty {
        Some("color") => TokenKind::Color,
        Some("number" | "dimension" | "fontWeight" | "duration") => TokenKind::Number,
        Some("string" | "fontFamily") => TokenKind::String,
        Some("boolean") => TokenKind::Flag,
        Some(_) => return None,
        None => match value {
            Json::Number(_) => TokenKind::Number,
            Json::Bool(_) => TokenKind::Flag,
            Json::String(s) if s.starts_with('#') => TokenKind::Color,
            Json::String(_) => TokenKind::String,
            Json::Object(o) if o.contains_key("components") || o.contains_key("hex") => {
                TokenKind::Color
            }
            _ => return None,
        },
    })
}

/// A DTCG value as the Design Tokens view writes it; aliases are resolved later.
fn dtcg_value(kind: TokenKind, value: &Json) -> Option<String> {
    match (kind, value) {
        (TokenKind::Color, Json::String(s)) => Some(s.clone()),
        (TokenKind::Color, Json::Object(o)) => {
            let alpha = o.get("alpha").and_then(Json::as_f64).unwrap_or(1.);
            if let Some(hex_text) = o.get("hex").and_then(Json::as_str) {
                let hex_text = hex_text.trim_start_matches('#').to_lowercase();
                return Some(if alpha < 1. {
                    format!("#{}{hex_text}", hex(alpha))
                } else {
                    format!("#{hex_text}")
                });
            }
            let c = o.get("components")?.as_array()?;
            let part = |i: usize| c.get(i).and_then(Json::as_f64);
            rgba_color(&serde_json::json!({
                "r": part(0)?, "g": part(1)?, "b": part(2)?, "a": alpha
            }))
        }
        (TokenKind::Number, Json::Number(n)) => n.as_f64().map(number_text),
        (TokenKind::Number, Json::String(s)) => {
            let digits = s
                .trim()
                .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            digits.parse::<f64>().ok().map(number_text)
        }
        (TokenKind::Number, Json::Object(o)) => o.get("value")?.as_f64().map(number_text),
        (TokenKind::String, Json::String(s)) => Some(s.clone()),
        (TokenKind::String, Json::Array(a)) => a.first().and_then(Json::as_str).map(str::to_string),
        (TokenKind::Flag, Json::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

/// One DTCG token found while walking the groups: its group path, kind and raw value.
struct Token {
    path: Vec<String>,
    kind: TokenKind,
    value: Json,
}

fn walk_dtcg(
    group: &serde_json::Map<String, Json>,
    inherited: Option<&str>,
    path: &mut Vec<String>,
    out: &mut Vec<Token>,
) {
    let ty = group.get("$type").and_then(Json::as_str).or(inherited);
    for (key, child) in group {
        if key.starts_with('$') {
            continue;
        }
        let Some(child) = child.as_object() else {
            continue;
        };
        path.push(key.clone());
        let is_group = |v: &Json| {
            v.as_object()
                .is_some_and(|o| o.contains_key("$value") || o.contains_key("value"))
        };
        let value = child
            .get("$value")
            .or_else(|| child.get("value").filter(|v| !is_group(v)));
        match value {
            Some(value) => {
                let own = child
                    .get("$type")
                    .or_else(|| child.get("type"))
                    .and_then(Json::as_str)
                    .or(ty);
                let alias = value.as_str().is_some_and(|s| s.starts_with('{'));
                if let Some(kind) = dtcg_kind(own, if alias { &Json::Null } else { value })
                    .or_else(|| alias.then_some(TokenKind::String))
                {
                    out.push(Token {
                        path: path.clone(),
                        kind,
                        value: value.clone(),
                    });
                }
            }
            _ => walk_dtcg(child, ty, path, out),
        }
        path.pop();
    }
}

/// A mode's name and the tokens its file gives.
type ModeTokens = (String, Vec<Token>);

/// Reads DTCG token files into one collection per collection name, with a mode per file.
/// Each file is `(file name, contents)`; Figma names them `Collection.Mode.tokens.json`
/// (or `Mode.tokens.json`), and its `$extensions` may name the mode too.
pub fn read_dtcg_files(files: &[(String, Json)]) -> Vec<Collection> {
    // Collection name -> modes -> tokens.
    let mut grouped: Vec<(String, Vec<ModeTokens>)> = Vec::new();
    for (file, json) in files {
        let Some(root) = json.as_object() else {
            continue;
        };
        let stem = file
            .trim_end_matches(".json")
            .trim_end_matches(".tokens")
            .to_string();
        let parts: Vec<&str> = stem.split('.').collect();
        let (collection, mode) = match parts.as_slice() {
            [.., c, m] => (collection_name(c), mode_name(m)),
            [m] => ("Tokens".to_string(), mode_name(m)),
            [] => ("Tokens".to_string(), "Default".to_string()),
        };
        let mode = root
            .get("$extensions")
            .and_then(|e| e.get("com.figma.modeName"))
            .and_then(Json::as_str)
            .map(mode_name)
            .unwrap_or(mode);
        let mut tokens = Vec::new();
        walk_dtcg(root, None, &mut Vec::new(), &mut tokens);
        match grouped.iter_mut().find(|(c, _)| *c == collection) {
            Some((_, modes)) => modes.push((mode, tokens)),
            None => grouped.push((collection, vec![(mode, tokens)])),
        }
    }
    let mut out = Vec::new();
    for (name, modes) in grouped {
        let mut collection = Collection {
            name: name.clone(),
            modes: modes.iter().map(|(m, _)| m.clone()).collect(),
            active: 0,
            variables: Vec::new(),
        };
        // The variables of every mode, in first-seen order, by their group path.
        let mut index: HashMap<Vec<String>, usize> = HashMap::new();
        let mut taken = Vec::new();
        for (_, tokens) in &modes {
            for token in tokens {
                if index.contains_key(&token.path) {
                    continue;
                }
                let var = unique(variable_name(&token.path.join("_")), &mut taken);
                index.insert(token.path.clone(), collection.variables.len());
                collection.variables.push(Variable {
                    name: var,
                    kind: token.kind,
                    values: vec![token.kind.default_value().to_string(); modes.len()],
                });
            }
        }
        for (mi, (_, tokens)) in modes.iter().enumerate() {
            for token in tokens {
                let vi = index[&token.path];
                let kind = collection.variables[vi].kind;
                let text = match token.value.as_str().and_then(|s| s.strip_prefix('{')) {
                    Some(alias) => {
                        let target: Vec<String> = alias
                            .trim_end_matches('}')
                            .split('.')
                            .map(str::to_string)
                            .collect();
                        index.get(&target).map(|&ti| {
                            let t = &collection.variables[ti];
                            format!("{name}.{}.{}", t.kind.category(), t.name)
                        })
                    }
                    None => dtcg_value(kind, &token.value),
                };
                if let Some(text) = text {
                    collection.variables[vi].values[mi] = text;
                }
            }
        }
        out.push(collection);
    }
    out
}

/// Reads token files exported from Figma, each `(file name, contents)`.
pub fn read_files(files: &[(String, String)]) -> Result<Vec<Collection>, String> {
    let mut rest = Vec::new();
    let mut out = Vec::new();
    for (name, text) in files {
        let json: Json =
            serde_json::from_str(text).map_err(|e| format!("{name} is not JSON: {e}"))?;
        match read_figma_variables(&json) {
            Some(collections) => out.extend(collections),
            None => rest.push((name.clone(), json)),
        }
    }
    out.extend(read_dtcg_files(&rest));
    if out.iter().all(|c| c.variables.is_empty()) {
        return Err("No design tokens found in the file".into());
    }
    Ok(out)
}

impl TokenSet {
    /// Adds imported collections; one with the same name as an existing collection
    /// replaces it, keeping its active mode when that mode is still there.
    pub fn merge(&mut self, collections: Vec<Collection>) {
        for mut collection in collections {
            match self
                .collections
                .iter_mut()
                .find(|c| c.name == collection.name)
            {
                Some(existing) => {
                    if let Some(active) = existing
                        .modes
                        .get(existing.active)
                        .and_then(|m| collection.modes.iter().position(|n| n == m))
                    {
                        collection.active = active;
                    }
                    *existing = collection;
                }
                None => self.collections.push(collection),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figma_rest_variables_become_collections_modes_and_aliases() {
        let json = serde_json::json!({
            "status": 200,
            "meta": {
                "variableCollections": {
                    "VariableCollectionId:1:1": {
                        "id": "VariableCollectionId:1:1",
                        "name": "brand colors",
                        "modes": [{"modeId": "1:0", "name": "Light"}, {"modeId": "1:1", "name": "dark mode"}],
                        "defaultModeId": "1:1",
                        "remote": false
                    },
                    "VariableCollectionId:2:1": {
                        "id": "VariableCollectionId:2:1",
                        "name": "Library",
                        "modes": [{"modeId": "2:0", "name": "Mode 1"}],
                        "remote": true
                    }
                },
                "variables": {
                    "VariableID:1:2": {
                        "name": "Surface/Primary",
                        "variableCollectionId": "VariableCollectionId:1:1",
                        "resolvedType": "COLOR",
                        "valuesByMode": {
                            "1:0": {"r": 1, "g": 1, "b": 1, "a": 1},
                            "1:1": {"r": 0.1, "g": 0.1, "b": 0.1, "a": 0.5}
                        }
                    },
                    "VariableID:1:3": {
                        "name": "Text",
                        "variableCollectionId": "VariableCollectionId:1:1",
                        "resolvedType": "COLOR",
                        "valuesByMode": {
                            "1:0": {"type": "VARIABLE_ALIAS", "id": "VariableID:1:2"},
                            "1:1": {"r": 1, "g": 0, "b": 0, "a": 1}
                        }
                    },
                    "VariableID:1:4": {
                        "name": "radius",
                        "variableCollectionId": "VariableCollectionId:1:1",
                        "resolvedType": "FLOAT",
                        "valuesByMode": {"1:0": 8, "1:1": 4.5}
                    },
                    "VariableID:1:5": {
                        "name": "label",
                        "variableCollectionId": "VariableCollectionId:1:1",
                        "resolvedType": "STRING",
                        "valuesByMode": {"1:0": "Hello", "1:1": "Hi"}
                    },
                    "VariableID:1:6": {
                        "name": "2 columns?",
                        "variableCollectionId": "VariableCollectionId:1:1",
                        "resolvedType": "BOOLEAN",
                        "valuesByMode": {"1:0": true, "1:1": false}
                    },
                    "VariableID:2:2": {
                        "name": "remote",
                        "variableCollectionId": "VariableCollectionId:2:1",
                        "resolvedType": "FLOAT",
                        "valuesByMode": {"2:0": 1}
                    }
                }
            }
        });
        let collections = read_figma_variables(&json).unwrap();
        assert_eq!(collections.len(), 1, "remote collections are left out");
        let c = &collections[0];
        assert_eq!(c.name, "BrandColors");
        assert_eq!(c.modes, ["Light", "DarkMode"]);
        assert_eq!(c.active, 1);
        let values: Vec<(&str, TokenKind, Vec<&str>)> = c
            .variables
            .iter()
            .map(|v| {
                (
                    v.name.as_str(),
                    v.kind,
                    v.values.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            values,
            [
                (
                    "surface_Primary",
                    TokenKind::Color,
                    vec!["#ffffff", "#801a1a1a"]
                ),
                (
                    "text",
                    TokenKind::Color,
                    vec!["BrandColors.colors.surface_Primary", "#ff0000"]
                ),
                ("radius", TokenKind::Number, vec!["8", "4.5"]),
                ("label", TokenKind::String, vec!["Hello", "Hi"]),
                ("v2_columns", TokenKind::Flag, vec!["true", "false"]),
            ]
        );
        // The imported set resolves, following the alias in the active mode.
        let mut set = TokenSet::default();
        set.merge(collections);
        set.collections[0].active = 0;
        let resolved = set.resolve();
        assert_eq!(
            resolved["BrandColors.colors.text"],
            resolved["BrandColors.colors.surface_Primary"]
        );
    }

    #[test]
    fn dtcg_mode_files_merge_into_one_collection() {
        let light = serde_json::json!({
            "color": {
                "$type": "color",
                "bg": {"$value": {"colorSpace": "srgb", "components": [1, 1, 1], "alpha": 1, "hex": "#FFFFFF"}},
                "fg": {"$value": "{color.bg}"}
            },
            "spacing": {"small": {"$type": "dimension", "$value": "8px"}},
            "font": {"$type": "fontFamily", "family": {"$value": ["Inter", "sans-serif"]}},
            "enabled": {"$type": "boolean", "$value": true}
        });
        let dark = serde_json::json!({
            "$extensions": {"com.figma.modeName": "Night"},
            "color": {
                "$type": "color",
                "bg": {"$value": {"colorSpace": "srgb", "components": [0, 0, 0], "alpha": 0.5}},
                "fg": {"$value": "#eeeeee"}
            },
            "spacing": {"small": {"$type": "dimension", "$value": {"value": 6, "unit": "px"}}}
        });
        let collections = read_dtcg_files(&[
            ("Theme.Light.tokens.json".into(), light),
            ("Theme.Dark.tokens.json".into(), dark),
        ]);
        assert_eq!(collections.len(), 1);
        let c = &collections[0];
        assert_eq!(c.name, "Theme");
        assert_eq!(c.modes, ["Light", "Night"]);
        let values: Vec<(&str, Vec<&str>)> = c
            .variables
            .iter()
            .map(|v| {
                (
                    v.name.as_str(),
                    v.values.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            values,
            [
                ("color_bg", vec!["#ffffff", "#80000000"]),
                ("color_fg", vec!["Theme.colors.color_bg", "#eeeeee"]),
                ("spacing_small", vec!["8", "6"]),
                ("font_family", vec!["Inter", ""]),
                ("enabled", vec!["true", "false"]),
            ]
        );
    }

    #[test]
    fn importing_again_replaces_the_collection() {
        let mut set = TokenSet::default();
        set.add_collection();
        let first = read_files(&[(
            "Brand.Light.tokens.json".into(),
            r##"{"a": {"$type": "number", "$value": 1}}"##.into(),
        )])
        .unwrap();
        set.merge(first);
        let again = read_files(&[
            (
                "Brand.Light.tokens.json".into(),
                r##"{"a": {"$type": "number", "$value": 2}}"##.into(),
            ),
            (
                "Brand.Dark.tokens.json".into(),
                r##"{"a": {"$type": "number", "$value": 3}}"##.into(),
            ),
        ])
        .unwrap();
        set.collections[1].active = 0;
        set.merge(again);
        assert_eq!(set.collections.len(), 2);
        assert_eq!(set.collections[1].variables[0].values, ["2", "3"]);
        assert!(read_files(&[("x.json".into(), "{}".into())]).is_err());
        assert!(read_files(&[("x.json".into(), "nope".into())]).is_err());
    }
}
