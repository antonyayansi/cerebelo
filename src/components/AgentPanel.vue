<script setup lang="ts">
import { defineAsyncComponent, nextTick, ref, watch } from "vue";
import { Bot, X } from "@lucide/vue";
import { agentError, loadAiSettings, runAgent, type AgentOutcome } from "../agent";

const MdPreview = defineAsyncComponent(async () => {
  const [module] = await Promise.all([
    import("md-editor-v3"),
    import("md-editor-v3/lib/style.css"),
  ]);
  return module.MdPreview;
});

type ChatMessage = {
  role: "user" | "assistant";
  content: string;
  reply: string;
  summary: string;
};

const props = defineProps<{
  noteId: string | null;
  noteTitle: string;
  noteMarkdown: string;
  theme: "light" | "dark";
  revision: number;
}>();

const emit = defineEmits<{
  close: [];
  replaceNote: [markdown: string];
}>();

const messages = ref<ChatMessage[]>([]);
const draft = ref("");
const busy = ref(false);
const errorText = ref("");
const hasKey = ref(false);
const providerLabel = ref("");
const list = ref<HTMLElement | null>(null);
const composer = ref<HTMLTextAreaElement | null>(null);

function providerName(provider: string) {
  return provider === "openai" ? "OpenAI" : "DeepSeek";
}

async function refreshSettings() {
  try {
    const settings = await loadAiSettings();
    hasKey.value = settings.hasKey;
    providerLabel.value = `${providerName(settings.provider)} · ${settings.model}`;
  } catch (error) {
    hasKey.value = false;
    errorText.value = agentError(error);
  }
}

function scrollToEnd() {
  void nextTick(() => {
    if (list.value) list.value.scrollTop = list.value.scrollHeight;
  });
}

async function send() {
  const prompt = draft.value.trim();
  if (!prompt || busy.value) return;
  errorText.value = "";
  const history = messages.value.map((message) => ({
    role: message.role,
    content: message.reply || message.content,
  }));
  messages.value.push({ role: "user", content: prompt, reply: "", summary: "" });
  draft.value = "";
  busy.value = true;
  scrollToEnd();
  try {
    const outcome: AgentOutcome = await runAgent({
      noteId: props.noteId,
      noteMarkdown: props.noteMarkdown,
      history,
      prompt,
    });
    if (outcome.noteMarkdown != null) emit("replaceNote", outcome.noteMarkdown);
    const summary = outcome.summary.trim();
    const reply = outcome.reply.trim();
    messages.value.push({
      role: "assistant",
      content: reply || summary || "Listo.",
      reply,
      summary,
    });
  } catch (error) {
    errorText.value = agentError(error);
  } finally {
    busy.value = false;
    scrollToEnd();
    void nextTick(() => composer.value?.focus());
  }
}

function onComposerKeydown(event: KeyboardEvent) {
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    void send();
  }
}

watch(
  () => props.revision,
  () => {
    void refreshSettings();
  },
);
watch(
  () => props.noteId,
  () => {
    messages.value = [];
    errorText.value = "";
  },
);

void refreshSettings();
void nextTick(() => composer.value?.focus());
</script>

<template>
  <aside class="agent-panel" aria-label="Agente">
    <header class="agent-header">
      <div>
        <strong><Bot :size="14" :stroke-width="1.8" /> Agente</strong>
        <span>{{ providerLabel || "Sin configurar" }}</span>
      </div>
      <button type="button" class="quiet-icon" aria-label="Cerrar agente" @click="emit('close')">
        <X :size="15" />
      </button>
    </header>

    <div ref="list" class="agent-log">
      <p v-if="!messages.length" class="agent-hint">
        Pide un cambio y reescribo {{ noteTitle || "esta nota" }}. Por ejemplo: ordena mis prioridades.
        Una pregunta o un diagrama se queda aquí, en Markdown.
      </p>
      <article v-for="(message, index) in messages" :key="index" :class="message.role">
        <p v-if="message.role === 'user'">{{ message.content }}</p>
        <template v-else>
          <p v-if="message.summary" class="agent-summary">{{ message.summary }}</p>
          <MdPreview
            v-if="message.reply"
            class="agent-reply"
            :editor-id="`agent-reply-${index}`"
            :model-value="message.reply"
            :theme="theme"
            preview-theme="github"
            language="en-US"
          />
        </template>
      </article>
      <p v-if="busy" class="agent-hint">Reescribiendo…</p>
    </div>

    <p v-if="!hasKey" class="agent-warning">Pega una API key en Preferencias.</p>
    <p v-if="errorText" class="agent-warning" role="alert">{{ errorText }}</p>

    <form class="agent-composer" @submit.prevent="send">
      <textarea
        ref="composer"
        v-model="draft"
        rows="3"
        placeholder="Ordena esta nota, o pide un diagrama"
        aria-label="Pedido para el agente"
        :disabled="busy"
        @keydown="onComposerKeydown"
      />
      <button type="submit" :disabled="busy || !hasKey || !draft.trim()">{{ busy ? "…" : "Enviar" }}</button>
    </form>
  </aside>
</template>

<style scoped>
.agent-panel {
  display: flex;
  width: 320px;
  min-width: 280px;
  max-width: 36vw;
  min-height: 0;
  flex: 0 0 320px;
  flex-direction: column;
  border-left: 1px solid var(--line);
  background: var(--panel-bg);
}
.agent-header {
  display: flex;
  min-height: 52px;
  flex: 0 0 auto;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 10px 8px 14px;
  border-bottom: 1px solid var(--line);
}
.agent-header strong {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  font-weight: 650;
}
.agent-header span {
  display: block;
  margin-top: 2px;
  color: var(--muted);
  font-size: 11px;
}
.agent-log {
  display: flex;
  flex: 1;
  min-height: 0;
  flex-direction: column;
  gap: 12px;
  overflow: auto;
  padding: 14px;
}
.agent-hint,
.agent-warning {
  margin: 0;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.45;
}
.agent-warning {
  padding: 0 14px 8px;
  color: var(--danger, #e02027);
}
.agent-log article.user p {
  margin: 0;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--editor-bg);
  color: var(--text);
  font-size: 13px;
  line-height: 1.45;
  white-space: pre-wrap;
}
.agent-summary {
  margin: 0 0 6px;
  color: var(--text);
  font-size: 13px;
  line-height: 1.4;
}
.agent-reply {
  background: transparent;
}
.agent-reply :deep(.md-editor-preview-wrapper) {
  height: auto;
  overflow: visible;
  background: transparent;
}
.agent-reply :deep(.md-editor-preview) {
  padding: 0;
  background: transparent;
  color: var(--text);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  font-size: 13px;
}
.agent-composer {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px 12px;
  border-top: 1px solid var(--line);
}
.agent-composer textarea {
  width: 100%;
  min-height: 68px;
  resize: vertical;
  padding: 8px 10px;
  border: 1px solid var(--line);
  border-radius: 8px;
  outline-color: var(--accent);
  background: var(--editor-bg);
  color: var(--text);
  font: inherit;
  font-size: 13px;
}
.agent-composer button {
  align-self: flex-end;
  height: 30px;
  padding: 0 12px;
  border: 0;
  border-radius: 6px;
  background: var(--text);
  color: var(--editor-bg);
  font-size: 12px;
  cursor: pointer;
}
.agent-composer button:disabled {
  opacity: 0.45;
  cursor: default;
}
</style>
