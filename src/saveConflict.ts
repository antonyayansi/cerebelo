export type ExternalEdit = "ignore" | "reload" | "ask";

export function decideExternalEdit(
  editor: string,
  acknowledged: string,
  lastWritten: string,
  disk: string,
): ExternalEdit {
  if (disk === editor || disk === acknowledged || disk === lastWritten) return "ignore";
  if (editor === acknowledged) return "reload";
  return "ask";
}
