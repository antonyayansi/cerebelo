use serde_yaml::{Mapping, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteDetails {
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub priority: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub has_frontmatter: bool,
    pub frontmatter_valid: bool,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiftedBlock {
    pub content: String,
    pub tags: Vec<String>,
    pub priority: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
}

pub fn inspect(content: &str) -> NoteDetails {
    let Some((yaml, body)) = split_frontmatter(content) else {
        return NoteDetails {
            title: None,
            tags: Vec::new(),
            priority: None,
            status: None,
            created: None,
            updated: None,
            has_frontmatter: false,
            frontmatter_valid: true,
            body: content.to_string(),
        };
    };
    match parse_mapping(yaml) {
        Ok(map) => details_from_mapping(&map, true, body.to_string()),
        Err(_) => NoteDetails {
            title: None,
            tags: Vec::new(),
            priority: None,
            status: None,
            created: None,
            updated: None,
            has_frontmatter: true,
            frontmatter_valid: false,
            body: content.to_string(),
        },
    }
}

pub fn stored_priority(value: &str) -> Option<String> {
    match canonical_priority(value) {
        PriorityWrite::Clear => None,
        PriorityWrite::Set(value) | PriorityWrite::Keep(value) => Some(value),
    }
}

pub fn stored_status(value: &str) -> Option<String> {
    let status = normalize_status(value);
    if status.is_empty() { None } else { Some(status) }
}

pub fn lift_organizational(content: &str) -> Option<LiftedBlock> {
    let (yaml, body) = split_frontmatter(content)?;
    let mut map = parse_mapping(yaml).ok()?;
    let details = details_from_mapping(&map, true, String::new());
    let mut removed = false;
    for key in ["tags", "priority", "status", "created", "updated"] {
        if map.remove(Value::String(key.into())).is_some() {
            removed = true;
        }
    }
    if !removed {
        return None;
    }
    let content = if map.is_empty() {
        body.to_string()
    } else {
        let yaml = serde_yaml::to_string(&Value::Mapping(map)).ok()?;
        format!("---\n{yaml}---\n{body}")
    };
    Some(LiftedBlock {
        content,
        tags: details.tags,
        priority: details.priority.as_deref().and_then(stored_priority),
        status: details.status.as_deref().and_then(stored_status),
        created: details.created,
        updated: details.updated,
    })
}

pub fn normalize_tag(raw: &str) -> Option<String> {
    let tag = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let tag = tag.to_lowercase();
    if tag.is_empty() || tag.chars().count() > 60 {
        None
    } else {
        Some(tag)
    }
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut seen = Vec::new();
    for tag in tags {
        if let Some(tag) = normalize_tag(tag) {
            if !seen.contains(&tag) {
                seen.push(tag);
            }
        }
    }
    seen
}

fn normalize_status(status: &str) -> String {
    let status = status.split_whitespace().collect::<Vec<_>>().join(" ");
    status.chars().take(80).collect()
}

enum PriorityWrite {
    Clear,
    Set(String),
    Keep(String),
}

fn canonical_priority(value: &str) -> PriorityWrite {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return PriorityWrite::Clear;
    }
    match trimmed.to_lowercase().as_str() {
        "low" => PriorityWrite::Set("low".into()),
        "normal" => PriorityWrite::Set("normal".into()),
        "high" => PriorityWrite::Set("high".into()),
        "urgent" => PriorityWrite::Set("urgent".into()),
        _ => PriorityWrite::Keep(trimmed.to_string()),
    }
}

fn details_from_mapping(map: &Mapping, valid: bool, body: String) -> NoteDetails {
    NoteDetails {
        title: string_value(map, "title"),
        tags: tags_from_mapping(map),
        priority: string_value(map, "priority"),
        status: string_value(map, "status"),
        created: string_value(map, "created"),
        updated: string_value(map, "updated"),
        has_frontmatter: true,
        frontmatter_valid: valid,
        body,
    }
}

fn tags_from_mapping(map: &Mapping) -> Vec<String> {
    let Some(value) = map.get(&Value::String("tags".into())) else {
        return Vec::new();
    };
    let raw = match value {
        Value::Sequence(items) => items.iter().filter_map(value_string).collect::<Vec<_>>(),
        other => value_string(other).into_iter().collect(),
    };
    normalize_tags(&raw)
}

fn string_value(map: &Mapping, key: &str) -> Option<String> {
    map.get(&Value::String(key.into()))
        .and_then(value_string)
        .filter(|value| !value.is_empty())
}

fn value_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(boolean) => Some(boolean.to_string()),
        _ => None,
    }
}

fn parse_mapping(yaml: &str) -> Result<Mapping, String> {
    if yaml.trim().is_empty() {
        return Ok(Mapping::new());
    }
    let value: Value = serde_yaml::from_str(yaml)
        .map_err(|_| "El frontmatter no es YAML válido. No se reescribirá.".to_string())?;
    match value {
        Value::Mapping(map) => Ok(map),
        Value::Null => Ok(Mapping::new()),
        _ => Err("El frontmatter tiene que ser un mapa YAML. No se reescribirá.".into()),
    }
}

fn split_frontmatter(content: &str) -> Option<(&str, &str)> {
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare == "---" {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organizational_frontmatter_is_lifted_and_the_body_stays() {
        let content = "---\ntags:\n- aplicación\ncreated: 2026-12-06\nupdated: 2026-12-06\n---\n# Hola\n\nCuerpo\n";
        let lifted = lift_organizational(content).unwrap();
        assert_eq!(lifted.content, "# Hola\n\nCuerpo\n");
        assert_eq!(lifted.tags, vec!["aplicación".to_string()]);
        assert_eq!(lifted.created.as_deref(), Some("2026-12-06"));
        assert!(lift_organizational("# Hola\n").is_none());
    }

    #[test]
    fn unknown_frontmatter_keys_stay_in_the_file() {
        let content = "---\ntitle: Hola\ncustom: true\ntags:\n- Nota\npriority: HIGH\n---\n# Hola\n";
        let lifted = lift_organizational(content).unwrap();
        assert!(lifted.content.ends_with("# Hola\n"));
        assert!(lifted.content.contains("custom:"));
        assert!(!lifted.content.contains("tags:"));
        assert_eq!(lifted.priority.as_deref(), Some("high"));
        assert_eq!(lifted.tags, vec!["nota".to_string()]);
    }

    #[test]
    fn invalid_frontmatter_is_not_rewritten() {
        let content = "---\n[\n---\n# Hola\n";
        assert!(!inspect(content).frontmatter_valid);
        assert!(lift_organizational(content).is_none());
    }
}
