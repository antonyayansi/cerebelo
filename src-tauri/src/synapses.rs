pub struct CatalogNote {
    pub id: String,
    pub folder: String,
    pub title: String,
}

pub fn outgoing_links(
    source_id: &str,
    source_folder: &str,
    content: &str,
    catalog: &[CatalogNote],
) -> Vec<String> {
    let mut ids = Vec::new();
    for reference in references(&readable(content)) {
        let Some(id) = resolve(source_folder, &reference.0, &reference.1, catalog) else {
            continue;
        };
        if id != source_id && !ids.iter().any(|existing: &String| existing == &id) {
            ids.push(id);
        }
    }
    ids
}

fn readable(content: &str) -> String {
    let mut output = String::new();
    let mut fenced = false;
    for line in content.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            output.push('\n');
            continue;
        }
        if fenced {
            output.push('\n');
            continue;
        }
        let mut inline = false;
        for character in line.chars() {
            if character == '`' {
                inline = !inline;
                output.push(' ');
                continue;
            }
            output.push(if inline { ' ' } else { character });
        }
    }
    output
}

fn references(content: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let chars: Vec<char> = content.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '[' && index + 1 < chars.len() && chars[index + 1] == '[' {
            if let Some((end, target, label)) = wiki_at(&chars, index + 2) {
                if !target.is_empty() {
                    found.push((target, label));
                }
                index = end;
                continue;
            }
        }
        if chars[index] == '[' && (index == 0 || chars[index - 1] != '!') {
            if let Some((end, label, target)) = markdown_at(&chars, index + 1) {
                if !target.is_empty() {
                    found.push((target, label));
                }
                index = end;
                continue;
            }
        }
        index += 1;
    }
    found
}

fn wiki_at(chars: &[char], start: usize) -> Option<(usize, String, String)> {
    let end = chars[start..].windows(2).position(|pair| pair == [']', ']'])? + start;
    let raw: String = chars[start..end].iter().collect();
    let mut parts = raw.splitn(2, '|');
    let target = parts.next().unwrap_or("").split('#').next().unwrap_or("").trim().to_string();
    let label = parts
        .next()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(&target)
        .to_string();
    Some((end + 2, target, label))
}

fn markdown_at(chars: &[char], start: usize) -> Option<(usize, String, String)> {
    let label_end = chars[start..].iter().position(|character| *character == ']')? + start;
    if label_end + 1 >= chars.len() || chars[label_end + 1] != '(' {
        return None;
    }
    let target_start = label_end + 2;
    let target_end = chars[target_start..].iter().position(|character| *character == ')')? + target_start;
    let label: String = chars[start..label_end].iter().collect();
    let target: String = chars[target_start..target_end].iter().collect();
    Some((target_end + 1, label, target))
}

fn resolve(folder: &str, raw_target: &str, label: &str, catalog: &[CatalogNote]) -> Option<String> {
    let target = clean_target(raw_target)?;
    let relative = relative_id(folder, &target);
    let direct = relative_id("", target.trim_start_matches("./"));
    if target.starts_with("./") || target.starts_with("../") {
        return lookup(catalog, &relative);
    }
    let direct_match = lookup(catalog, &direct);
    let relative_match = lookup(catalog, &relative);
    if direct_match.is_some() && relative_match.is_some() && direct_match != relative_match && !target.contains('/') {
        return relative_match;
    }
    if direct_match.is_some() || relative_match.is_some() {
        return direct_match.or(relative_match);
    }
    let stem = direct
        .strip_suffix(".md")
        .or_else(|| direct.strip_suffix(".MD"))
        .unwrap_or(&direct);
    let wanted = [slug(stem), slug(label), slug(&target)]
        .into_iter()
        .filter(|item| !item.is_empty())
        .collect::<Vec<_>>();
    let matches = catalog
        .iter()
        .filter(|note| {
            let file_name = note.id.split('/').next_back().unwrap_or("");
            let file_stem = file_name
                .strip_suffix(".md")
                .or_else(|| file_name.strip_suffix(".MD"))
                .unwrap_or(file_name);
            wanted.iter().any(|item| item == &slug(&note.title) || item == &slug(file_stem))
        })
        .collect::<Vec<_>>();
    if matches.len() == 1 {
        return Some(matches[0].id.clone());
    }
    let in_folder = matches
        .into_iter()
        .filter(|note| note.folder == folder)
        .collect::<Vec<_>>();
    if in_folder.len() == 1 {
        Some(in_folder[0].id.clone())
    } else {
        None
    }
}

fn lookup(catalog: &[CatalogNote], id: &str) -> Option<String> {
    catalog
        .iter()
        .find(|note| note.id.eq_ignore_ascii_case(id))
        .map(|note| note.id.clone())
}

fn relative_id(folder: &str, target: &str) -> String {
    let mut parts = if target.starts_with('/') {
        Vec::new()
    } else {
        folder.split('/').filter(|part| !part.is_empty()).map(str::to_string).collect::<Vec<_>>()
    };
    for segment in target.trim_start_matches('/').split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            parts.pop();
        } else {
            parts.push(segment.to_string());
        }
    }
    let id = parts.join("/");
    if id.is_empty() {
        String::new()
    } else if id.to_ascii_lowercase().ends_with(".md") {
        id
    } else {
        format!("{id}.md")
    }
}

fn clean_target(raw: &str) -> Option<String> {
    let mut target = raw.trim().trim_matches(|character| character == '<' || character == '>').trim();
    if target.is_empty() || target.starts_with('#') {
        return None;
    }
    if target.contains("://") || target.starts_with("//") {
        return None;
    }
    target = target.split(['?', '#']).next().unwrap_or(target);
    let target = target.replace('\\', "/");
    if target.is_empty() { None } else { Some(target) }
}

fn slug(value: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in value.trim().chars() {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            slug.extend(character.to_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<CatalogNote> {
        vec![
            CatalogNote { id: "idea.md".into(), folder: String::new(), title: "Idea".into() },
            CatalogNote { id: "notas/otra.md".into(), folder: "notas".into(), title: "Otra".into() },
        ]
    }

    #[test]
    fn wikilinks_and_markdown_links_resolve_and_code_does_not() {
        let content = "# Idea\n\nVer [[Otra]] y [texto](notas/otra.md).\n\n```\n[[Idea]]\n```\n\n<https://ejemplo.test>\n";
        let links = outgoing_links("idea.md", "", content, &catalog());
        assert_eq!(links, vec!["notas/otra.md".to_string()]);
    }

    #[test]
    fn ambiguous_titles_do_not_invent_a_target() {
        let catalog = vec![
            CatalogNote { id: "a/nota.md".into(), folder: "a".into(), title: "Nota".into() },
            CatalogNote { id: "b/nota.md".into(), folder: "b".into(), title: "Nota".into() },
        ];
        let links = outgoing_links("raiz.md", "", "[[Nota]]", &catalog);
        assert!(links.is_empty());
    }
}
