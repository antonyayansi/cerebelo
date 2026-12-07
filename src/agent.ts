import { invoke } from "@tauri-apps/api/core";

export type AiProvider = "deepseek" | "openai";

export type AiSettings = {
  provider: AiProvider;
  model: string;
  hasKey: boolean;
  keyHint: string;
};

export type AgentHistoryMessage = {
  role: "user" | "assistant";
  content: string;
};

export type AgentOutcome = {
  reply: string;
  noteMarkdown: string | null;
  summary: string;
};

export function loadAiSettings() {
  return invoke<AiSettings>("ai_settings");
}

export function saveAiSettings(provider: AiProvider, model: string, apiKey: string) {
  return invoke<AiSettings>("save_ai_settings", {
    provider,
    model,
    apiKey: apiKey.trim() ? apiKey.trim() : null,
  });
}

export function clearAiKey() {
  return invoke<AiSettings>("clear_ai_key");
}

export function runAgent(input: {
  noteId: string | null;
  noteMarkdown: string;
  history: AgentHistoryMessage[];
  prompt: string;
}) {
  return invoke<AgentOutcome>("run_agent", input);
}

export function agentError(error: unknown) {
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return "No se pudo consultar al agente.";
}
