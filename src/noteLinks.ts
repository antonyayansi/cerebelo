export type LinkCatalogNote = {
  id: string;
  folder: string;
  title: string;
};

export type NoteEdge = {
  id: string;
  source: string;
  target: string;
};

function slugifyNoteName(value: string) {
  let slug = "";
  let separator = false;
  for (const character of value.trim().toLocaleLowerCase()) {
    if (/[\p{L}\p{N}]/u.test(character)) {
      if (separator && slug) slug += "-";
      slug += character;
      separator = false;
    } else {
      separator = true;
    }
  }
  return slug;
}

function cleanLinkTarget(raw: string) {
  let target = raw.trim().replace(/^<|>$/g, "");
  target = target.replace(/\s+(["'])(?:\\.|(?!\1).)*\1\s*$/, "").trim();
  if (!target || target.startsWith("#")) return null;
  if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(target)) return null;
  try {
    target = decodeURIComponent(target);
  } catch {
    return null;
  }
  target = target.split(/[?#]/, 1)[0].replace(/\\/g, "/");
  return target || null;
}

function noteIdFromParts(parts: string[]) {
  const id = parts.filter(Boolean).join("/");
  if (!id) return "";
  return /\.md$/i.test(id) ? id : `${id}.md`;
}

function relativeNoteId(folder: string, target: string) {
  const parts = target.startsWith("/") ? [] : folder.split("/").filter(Boolean);
  for (const segment of target.replace(/^\/+/, "").split("/")) {
    if (!segment || segment === ".") continue;
    if (segment === "..") parts.pop();
    else parts.push(segment);
  }
  return noteIdFromParts(parts);
}

function lookupId(byId: Map<string, string>, id: string) {
  if (!id) return null;
  return byId.get(id.toLocaleLowerCase()) ?? null;
}

export function resolveNoteLink(
  source: LinkCatalogNote,
  rawTarget: string,
  label: string,
  catalog: LinkCatalogNote[],
  index?: Map<string, string>,
) {
  const target = cleanLinkTarget(rawTarget);
  if (!target) return null;
  const byId = index ?? new Map(catalog.map((note) => [note.id.toLocaleLowerCase(), note.id]));
  const relativeId = relativeNoteId(source.folder, target);
  const directId = relativeNoteId("", target.replace(/^\.\//, ""));
  if (target.startsWith("./") || target.startsWith("../")) return lookupId(byId, relativeId);
  const direct = lookupId(byId, directId);
  const relative = lookupId(byId, relativeId);
  if (direct && relative && direct !== relative && !target.includes("/")) return relative;
  if (direct || relative) return direct ?? relative;

  const stem = directId.replace(/\.md$/i, "");
  const wanted = new Set(
    [slugifyNoteName(stem), slugifyNoteName(label), slugifyNoteName(target)].filter(Boolean),
  );
  const matches = catalog.filter((note) => {
    const fileStem = note.id.split("/").pop()?.replace(/\.md$/i, "") ?? "";
    return wanted.has(slugifyNoteName(note.title)) || wanted.has(slugifyNoteName(fileStem));
  });
  if (matches.length === 1) return matches[0].id;
  const inFolder = matches.filter((note) => note.folder === source.folder);
  return inFolder.length === 1 ? inFolder[0].id : null;
}

function readableMarkdown(content: string) {
  return content.replace(/```[\s\S]*?```/g, " ").replace(/`[^`\n]*`/g, " ");
}

function collectReferences(content: string) {
  const references: Array<{ target: string; label: string }> = [];
  const markdownLinks = /\[([^\]]*)\]\(([^)]+)\)/g;
  let match: RegExpExecArray | null;
  while ((match = markdownLinks.exec(content))) {
    if (match.index > 0 && content[match.index - 1] === "!") continue;
    references.push({ label: match[1], target: match[2] });
  }
  const wikiLinks = /\[\[([^\]|#]+)(?:#[^\]|]+)?(?:\|([^\]]+))?\]\]/g;
  while ((match = wikiLinks.exec(content))) {
    const target = match[1].trim();
    if (!target) continue;
    references.push({ label: match[2]?.trim() || target, target });
  }
  const definitions = new Map<string, string>();
  const definitionPattern = /^\s{0,3}\[([^\]]+)\]:\s+(\S+)/gm;
  while ((match = definitionPattern.exec(content))) {
    definitions.set(match[1].trim().toLocaleLowerCase(), match[2]);
  }
  const referenceUses = /\[([^\]]+)\]\[([^\]]*)\]/g;
  while ((match = referenceUses.exec(content))) {
    if (match[1].startsWith("^")) continue;
    const key = (match[2] || match[1]).trim().toLocaleLowerCase();
    const target = definitions.get(key);
    if (target) references.push({ label: match[1], target });
  }
  return references;
}

export function unresolvedNoteLinks(
  source: LinkCatalogNote,
  content: string,
  catalog: LinkCatalogNote[],
) {
  const index = new Map(catalog.map((note) => [note.id.toLocaleLowerCase(), note.id]));
  const labels: string[] = [];
  const seen = new Set<string>();
  for (const reference of collectReferences(readableMarkdown(content))) {
    if (resolveNoteLink(source, reference.target, reference.label, catalog, index)) continue;
    const label = reference.label || reference.target;
    if (!label || seen.has(label)) continue;
    seen.add(label);
    labels.push(label);
  }
  return labels;
}

export function findNoteConnections(
  source: LinkCatalogNote,
  content: string,
  catalog: LinkCatalogNote[],
) {
  const index = new Map(catalog.map((note) => [note.id.toLocaleLowerCase(), note.id]));
  const ids = new Set<string>();
  for (const reference of collectReferences(readableMarkdown(content))) {
    const id = resolveNoteLink(source, reference.target, reference.label, catalog, index);
    if (id && id !== source.id) ids.add(id);
  }
  return [...ids];
}

export function undirectedEdges(notes: Array<{ id: string; connections: string[] }>): NoteEdge[] {
  const ids = new Set(notes.map((note) => note.id));
  const seen = new Set<string>();
  const edges: NoteEdge[] = [];
  for (const note of notes) {
    for (const target of note.connections) {
      if (!ids.has(target) || target === note.id) continue;
      const id = note.id < target ? `${note.id}\0${target}` : `${target}\0${note.id}`;
      if (seen.has(id)) continue;
      seen.add(id);
      edges.push({ id, source: note.id, target });
    }
  }
  return edges;
}
