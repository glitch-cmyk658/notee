use serde_json::{json, Value};

use super::map::DocMap;

// Unlike display ranges, edits must never be clamped into a document or
// cross Markdown between two @py blocks. Resolve requests travel in the
// opposite direction and need their original virtual coordinates back.
#[derive(Clone, Copy)]
enum Direction {
    ToNote,
    ToPython,
}

fn map_text_edit(edit: &Value, map: &DocMap, direction: Direction) -> Option<Value> {
    let mut out = edit.clone();
    let range = out.get_mut("range")?;
    let mut convert = |key: &str| {
        let line = range.get_mut(key)?.get_mut("line")?;
        let original = u32::try_from(line.as_u64()?).ok()?;
        let (note, mapped) = match direction {
            Direction::ToNote => {
                let note = original.checked_sub(map.header_lines)?;
                (note, note)
            }
            Direction::ToPython => (original, original.checked_add(map.header_lines)?),
        };
        *line = json!(mapped);
        Some(note)
    };
    let start = convert("start")?;
    let end = convert("end")?;
    if end < start || end >= map.line_count || !(start..=end).all(|line| map.code_line(line)) {
        return None;
    }
    Some(out)
}

pub fn translate_hover(result: Value, map: &DocMap) -> Value {
    if result.is_null() {
        return Value::Null;
    }
    let mut result = result;
    if let Some(range) = result.get("range").cloned() {
        match map.map_range(&range) {
            Some(mapped) => result["range"] = mapped,
            None => {
                if let Some(object) = result.as_object_mut() {
                    object.remove("range");
                }
            }
        }
    }
    result
}

/// Map a virtual header position to its note directive line, if it has one.
fn header_range(map: &DocMap, range: &Value) -> Option<Value> {
    let line = range.pointer("/start/line")?.as_u64()? as u32;
    let note_line = map.header_line_target(line)?;
    Some(json!({
        "start": {"line": note_line, "character": 0},
        "end": {"line": note_line, "character": 0}
    }))
}

/// Map a Location from virtual to note coordinates. `None` means the location
/// points into the injected header without a matching directive and must be
/// dropped rather than leaking virtual line numbers.
fn translate_location(location: &Value, map: &DocMap) -> Option<Value> {
    let mut out = location.clone();
    let Some(uri) = location.get("uri").and_then(Value::as_str) else {
        return Some(out);
    };
    if uri != map.virtual_uri {
        return Some(out);
    }
    let range = location.get("range")?;
    let mapped = match map.map_range(range) {
        Some(mapped) => mapped,
        None => header_range(map, range)?,
    };
    out["uri"] = json!(map.note_uri);
    out["range"] = mapped;
    Some(out)
}

fn translate_location_link(link: &Value, map: &DocMap) -> Option<Value> {
    let mut out = link.clone();
    if let Some(range) = link.get("originSelectionRange").cloned() {
        match map.map_range(&range) {
            Some(mapped) => out["originSelectionRange"] = mapped,
            None => {
                if let Some(object) = out.as_object_mut() {
                    object.remove("originSelectionRange");
                }
            }
        }
    }
    let target_matches =
        link.get("targetUri").and_then(Value::as_str) == Some(map.virtual_uri.as_str());
    if target_matches {
        let target_range = link.get("targetRange")?;
        let target_selection = link.get("targetSelectionRange").unwrap_or(target_range);
        let map_target = |range: &Value| map.map_range(range).or_else(|| header_range(map, range));
        out["targetUri"] = json!(map.note_uri);
        out["targetRange"] = map_target(target_range)?;
        out["targetSelectionRange"] = map_target(target_selection)?;
    }
    Some(out)
}

pub fn translate_definition(result: Value, map: &DocMap) -> Value {
    match result {
        Value::Null => Value::Null,
        Value::Array(items) => {
            let mapped: Vec<Value> = items
                .iter()
                .filter_map(|item| {
                    if item.get("targetUri").is_some() {
                        translate_location_link(item, map)
                    } else {
                        translate_location(item, map)
                    }
                })
                .collect();
            if mapped.is_empty() {
                Value::Null
            } else {
                Value::Array(mapped)
            }
        }
        Value::Object(object) if object.contains_key("targetUri") => {
            translate_location_link(&Value::Object(object), map).unwrap_or(Value::Null)
        }
        other => translate_location(&other, map).unwrap_or(Value::Null),
    }
}

fn translate_completion_item(item: &Value, map: &DocMap, direction: Direction) -> Option<Value> {
    let mut out = item.clone();
    if let Some(edit) = item.get("textEdit") {
        out["textEdit"] = map_text_edit(edit, map, direction)?;
    }
    if let Some(edits) = item.get("additionalTextEdits").and_then(Value::as_array) {
        let mapped: Vec<Value> = edits
            .iter()
            .map(|edit| map_text_edit(edit, map, direction))
            .collect::<Option<Vec<_>>>()?;
        out["additionalTextEdits"] = Value::Array(mapped);
    }
    Some(out)
}

pub fn completion_for_python(item: &Value, map: &DocMap) -> Option<Value> {
    translate_completion_item(item, map, Direction::ToPython)
}

pub fn translate_completion(result: Value, map: &DocMap) -> Value {
    match result {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .filter_map(|item| translate_completion_item(item, map, Direction::ToNote))
                .collect(),
        ),
        Value::Object(mut object) => {
            if let Some(items) = object.get("items").and_then(Value::as_array).cloned() {
                let mapped = items
                    .iter()
                    .filter_map(|item| translate_completion_item(item, map, Direction::ToNote))
                    .collect();
                object.insert("items".to_string(), Value::Array(mapped));
            }
            Value::Object(object)
        }
        other => other,
    }
}

pub fn translate_resolved_item(mut item: Value, map: &DocMap) -> Value {
    if let Some(edit) = item.get("textEdit").cloned() {
        match map_text_edit(&edit, map, Direction::ToNote) {
            Some(mapped) => item["textEdit"] = mapped,
            None => {
                if let Some(object) = item.as_object_mut() {
                    object.remove("textEdit");
                }
            }
        }
    }
    if let Some(edits) = item
        .get("additionalTextEdits")
        .and_then(Value::as_array)
        .cloned()
    {
        let mapped: Vec<Value> = edits
            .iter()
            .filter_map(|edit| map_text_edit(edit, map, Direction::ToNote))
            .collect();
        if mapped.is_empty() {
            if let Some(object) = item.as_object_mut() {
                object.remove("additionalTextEdits");
            }
        } else {
            item["additionalTextEdits"] = Value::Array(mapped);
        }
    }
    item
}

/// Map pyright diagnostics to note coordinates, dropping anything that points
/// into the injected header.
pub fn translate_diagnostics(diagnostics: &[Value], map: &DocMap) -> Vec<Value> {
    let mut out = Vec::new();
    for diagnostic in diagnostics {
        let Some(range) = diagnostic.get("range") else {
            continue;
        };
        let Some(mapped_range) = map.map_range(range) else {
            continue;
        };
        let Some(start_line) = mapped_range.pointer("/start/line").and_then(Value::as_u64) else {
            continue;
        };
        let start_line = start_line as u32;
        if !map.code_line(start_line) {
            continue;
        }
        let mut mapped_range = mapped_range;
        let end_line = mapped_range
            .pointer("/end/line")
            .and_then(Value::as_u64)
            .unwrap_or(u64::from(start_line)) as u32;
        if !map.code_line(end_line) {
            let start_char = mapped_range
                .pointer("/start/character")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            mapped_range["end"] = json!({
                "line": start_line,
                "character": start_char
            });
        }
        let mut diagnostic = diagnostic.clone();
        diagnostic["range"] = mapped_range;
        if let Some(related) = diagnostic
            .get("relatedInformation")
            .and_then(Value::as_array)
            .cloned()
        {
            let mut mapped_related = Vec::new();
            for info in &related {
                let Some(location) = info.get("location") else {
                    continue;
                };
                let Some(mapped_location) = translate_location(location, map) else {
                    continue;
                };
                let mut info_out = info.clone();
                info_out["location"] = mapped_location;
                mapped_related.push(info_out);
            }
            diagnostic["relatedInformation"] = Value::Array(mapped_related);
        }
        out.push(diagnostic);
    }
    out
}
