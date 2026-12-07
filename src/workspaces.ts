export function rememberWorkspace(recent: readonly string[], path: string, limit = 8): string[] {
  const cleaned = path.trim();
  if (!cleaned) return recent.slice(0, limit);
  return [cleaned, ...recent.filter((item) => item !== cleaned)].slice(0, limit);
}

export function workspaceLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}
