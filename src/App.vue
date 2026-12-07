<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import AgentPanel from "./components/AgentPanel.vue";
import NeuronGraph from "./components/NeuronGraph.vue";
import PrioritySelect from "./components/PrioritySelect.vue";
import { agentError, clearAiKey, loadAiSettings, saveAiSettings, type AiProvider, type AiSettings } from "./agent";
import { resolveNoteLink, unresolvedNoteLinks } from "./noteLinks";
import type { UploadImgEvent } from "md-editor-v3";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { decideExternalEdit } from "./saveConflict";
import { rememberWorkspace, workspaceLabel } from "./workspaces";
import {
  ArrowRight,
  Bot,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Eye,
  FilePlus2,
  FileText,
  Files,
  Folder,
  FolderPlus,
  Monitor,
  Moon,
  MoreVertical,
  Network,
  Pencil,
  Plus,
  Search,
  Settings,
  Sparkles,
  Sun,
  Trash2,
  X,
  PencilLine,
} from "@lucide/vue";

const markdownEditor = Promise.all([
  import("md-editor-v3"),
  import("md-editor-v3/lib/style.css"),
]).then(([module]) => module);
const MdEditor = defineAsyncComponent(async () => (await markdownEditor).MdEditor);
const MdPreview = defineAsyncComponent(async () => (await markdownEditor).MdPreview);

type NoteSummary = {
  id: string;
  folder: string;
  title: string;
  preview: string;
  modifiedAt: number;
  tags: string[];
  priority: string | null;
  status: string | null;
  created: string | null;
  updated: string | null;
  frontmatterValid: boolean;
  snippet?: string | null;
};

type EditorMode = "edit" | "split" | "preview";
type Appearance = "system" | "light" | "dark";
type EditorFont = "mackinac" | "system" | "sans" | "serif" | "mono";
type RenameTarget =
  | { kind: "note"; id: string; currentName: string }
  | { kind: "folder"; path: string; currentName: string };
type SynapseRecord = {
  id: string;
  sourceId: string;
  targetId: string;
  relationType: string;
  origin: string;
};

type LiftedNote = {
  id: string;
  content: string;
};

const relationTypes = [
  { id: "connection", label: "Conexión" },
  { id: "semantic", label: "Sentido" },
  { id: "dependency", label: "Dependencia" },
  { id: "inspiration", label: "Inspiración" },
  { id: "contradiction", label: "Contradicción" },
  { id: "hierarchy", label: "Jerarquía" },
] as const;

const preferenceKey = "cerebelo.preferences.v2";
const legacyPreferenceKey = "cerebelo.preferences.v1";
const defaultPreferences = {
  appearance: "system" as Appearance,
  editorFont: "mackinac" as EditorFont,
  editorFontSize: 14,
  accent: "blue" as const,
};
const accentOptions = [
  { value: "blue", label: "Azul Cerebelo", light: "#252b67", dark: "#a6aadf", softLight: "#e8e9f2", softDark: "#30324a" },
  { value: "red", label: "Rojo Cerebelo", light: "#e02027", dark: "#ff7278", softLight: "#f8e6e7", softDark: "#4b2b2d" },
  { value: "graphite", label: "Grafito", light: "#454c55", dark: "#c1cad5", softLight: "#e9eaec", softDark: "#363b42" },
] as const;
type AccentName = (typeof accentOptions)[number]["value"];

function isAppearance(value: unknown): value is Appearance {
  return value === "system" || value === "light" || value === "dark";
}

function isEditorFont(value: unknown): value is EditorFont {
  return (
    value === "mackinac" ||
    value === "system" ||
    value === "sans" ||
    value === "serif" ||
    value === "mono"
  );
}

function isAccent(value: unknown): value is AccentName {
  return accentOptions.some((option) => option.value === value);
}

function loadPreferences() {
  try {
    const current = localStorage.getItem(preferenceKey);
    const stored = JSON.parse(
      current ?? localStorage.getItem(legacyPreferenceKey) ?? "null",
    ) as Record<string, unknown> | null;
    const replaceLegacySystemFont = !current && stored?.editorFont === "system";
    return {
      appearance: isAppearance(stored?.appearance)
        ? stored.appearance
        : defaultPreferences.appearance,
      editorFont:
        replaceLegacySystemFont || !isEditorFont(stored?.editorFont)
          ? defaultPreferences.editorFont
          : stored.editorFont,
      editorFontSize:
        typeof stored?.editorFontSize === "number" && Number.isFinite(stored.editorFontSize)
          ? Math.min(24, Math.max(12, Math.round(stored.editorFontSize)))
          : defaultPreferences.editorFontSize,
      accent: isAccent(stored?.accent) ? stored.accent : defaultPreferences.accent,
    };
  } catch (error) {
    console.error("No se pudieron cargar las preferencias de Cerebelo.", error);
    return defaultPreferences;
  }
}

function readRecentWorkspaces(): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem("cerebelo.workspaces") ?? "[]") as unknown;
    if (!Array.isArray(stored)) return [];
    return stored.filter((item): item is string => typeof item === "string").slice(0, 8);
  } catch {
    return [];
  }
}

const restoredPreferences = loadPreferences();
const errorMessage = ref("");

const workspacePath = ref(localStorage.getItem("cerebelo.workspace") ?? "");
const recentWorkspaces = ref<string[]>(readRecentWorkspaces());
const workspaceMenuOpen = ref(false);
const notes = ref<NoteSummary[]>([]);
const allNotes = ref<NoteSummary[]>([]);
const totalNotes = ref(0);
const folderPaths = ref<string[]>([]);
const selectedFolder = ref<string | null>(null);
const searchQuery = ref("");
const selectedTags = ref<string[]>([]);
const selectedPriority = ref("");
const noteSort = ref<"recent" | "priority">("recent");
const tagDraft = ref("");
const tagFieldOpen = ref(false);
const tagInput = ref<HTMLInputElement | null>(null);
const statusDraft = ref("");
const statusFieldOpen = ref(false);
const statusInput = ref<HTMLInputElement | null>(null);
const linkComposerOpen = ref(false);
const metadataBusy = ref(false);
const paletteOpen = ref(false);
const paletteQuery = ref("");
const paletteIndex = ref(0);
const paletteHits = ref<NoteSummary[]>([]);
const paletteInput = ref<HTMLInputElement | null>(null);
const noteHistory = ref<string[]>([]);
const historyIndex = ref(-1);
const recentNoteIds = ref<string[]>([]);
let browsingHistory = false;
const knownPriorities = ["low", "normal", "high", "urgent"];
const selectedNoteId = ref<string | null>(null);
const activeNote = ref<NoteSummary | null>(null);
const activeContent = ref("");
const editorMode = ref<EditorMode>("split");
const loading = ref(false);
const saveState = ref<"saved" | "saving" | "error">("saved");
const acknowledgedContent = ref("");
const lastWrittenContent = ref("");
const conflictChoice = ref<{ disk: string; missing: boolean } | null>(null);
const newWorkspaceOpen = ref(false);
const newWorkspaceName = ref("");
const newWorkspaceBusy = ref(false);
const moveFolderFrom = ref<string | null>(null);
const moveFolderDestination = ref("");
const moveFolderBusy = ref(false);
const loadingNote = ref(false);
const actionsMenuOpen = ref(false);
const noteContextMenu = ref<{ note: NoteSummary; x: number; y: number } | null>(null);
const folderContextMenu = ref<{ path: string; x: number; y: number } | null>(null);
const settingsOpen = ref(false);
const agentOpen = ref(false);
const aiProvider = ref<AiProvider>("deepseek");
const aiModel = ref("deepseek-flash");
const aiKeyDraft = ref("");
const aiHasKey = ref(false);
const aiKeyHint = ref("");
const aiSettingsError = ref("");
const aiSaving = ref(false);
const aiRevision = ref(0);
const folderDialogOpen = ref(false);
const pendingDeleteFolder = ref<string | null>(null);
const folderDeleteBusy = ref(false);
const folderName = ref("");
const renameTarget = ref<RenameTarget | null>(null);
const renameValue = ref("");
const renameError = ref("");
const renameBusy = ref(false);
const draggingNoteId = ref<string | null>(null);
const dragOverFolder = ref<string | null>(null);
const graphViewOpen = ref(false);
const graphNotes = ref<NoteSummary[]>([]);
const synapses = ref<SynapseRecord[]>([]);
const synapseFilter = ref("");
const newRelationType = ref<(typeof relationTypes)[number]["id"]>("connection");
const newRelationTarget = ref("");
const graphLoading = ref(false);
const graphError = ref("");
const appearance = ref<Appearance>(restoredPreferences.appearance);
const systemTheme = ref<"light" | "dark">("light");
const editorFont = ref<EditorFont>(restoredPreferences.editorFont);
const editorFontSize = ref(restoredPreferences.editorFontSize);
const accent = ref<AccentName>(restoredPreferences.accent);

let saveTimer: ReturnType<typeof setTimeout> | null = null;
let searchTimer: ReturnType<typeof setTimeout> | null = null;
let externalRefreshTimer: ReturnType<typeof setTimeout> | null = null;
let searchRequest = 0;
let saveQueue = Promise.resolve();
let unlistenFiles: UnlistenFn | undefined;
let unlistenClose: UnlistenFn | undefined;
let closingWindow = false;
let unlistenThemeChange: (() => void) | null = null;
let systemMediaQuery: MediaQueryList | null = null;

const selectedNote = computed(
  () => (activeNote.value?.id === selectedNoteId.value ? activeNote.value : null),
);
const folders = computed(() =>
  folderPaths.value.map((path) => {
    const segments = path.split("/");
    return {
      path,
      name: segments[segments.length - 1] || path,
      depth: segments.length - 1,
      count: allNotes.value.filter(
        (note) => note.folder === path || note.folder.startsWith(`${path}/`),
      ).length,
    };
  }),
);
const visibleNotes = computed(() => {
  const filtered = notes.value.filter((note) => {
    const folderMatches =
      selectedFolder.value === null ||
      note.folder === selectedFolder.value ||
      note.folder.startsWith(`${selectedFolder.value}/`);
    const tagsMatch = selectedTags.value.every((tag) => note.tags.includes(tag));
    const priorityMatch =
      !selectedPriority.value || (note.priority || "normal") === selectedPriority.value;
    return folderMatches && tagsMatch && priorityMatch;
  });
  if (noteSort.value !== "priority") return filtered;
  const rank: Record<string, number> = { urgent: 0, high: 1, normal: 2, low: 3 };
  return [...filtered].sort(
    (left, right) =>
      (rank[left.priority || "normal"] ?? 4) - (rank[right.priority || "normal"] ?? 4) ||
      right.modifiedAt - left.modifiedAt,
  );
});
const tagCounts = computed(() => {
  const counts = new Map<string, number>();
  for (const note of allNotes.value) {
    for (const tag of note.tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
  }
  return [...counts.entries()].sort(
    (left, right) => right[1] - left[1] || left[0].localeCompare(right[0]),
  );
});
const paletteCommands = computed(() => {
  const commands = [
    { id: "new", label: "Nueva nota", hint: newNoteShortcut, run: () => void createNote() },
    { id: "folder", label: "Elegir carpeta", hint: "", run: () => void chooseWorkspace() },
    { id: "rebuild", label: "Reconstruir índice", hint: "", run: () => void rebuildSearchIndex() },
    { id: "rename-tag", label: "Renombrar etiqueta", hint: selectedTags.value[0] ?? "", run: () => void renameTagFromPalette() },
    { id: "graph", label: "Conexiones", hint: "", run: () => openGraphView() },
    { id: "agent", label: "Agente", hint: "⌘J", run: () => openAgent() },
  ];
  const query = paletteQuery.value.trim().toLowerCase();
  const notesForPalette = (query ? paletteHits.value : recentPaletteNotes.value).map((note) => ({
    id: `note:${note.id}`,
    label: note.title,
    hint: query ? note.snippet || note.folder || note.id : "Reciente",
    run: () => void selectNote(note.id),
  }));
  const matchingCommands = query
    ? commands.filter(
        (item) => item.label.toLowerCase().includes(query) || item.hint.toLowerCase().includes(query),
      )
    : commands;
  return [...matchingCommands, ...notesForPalette];
});
const recentPaletteNotes = computed(() =>
  recentNoteIds.value
    .map((id) => allNotes.value.find((note) => note.id === id))
    .filter((note): note is NoteSummary => note !== undefined)
    .slice(0, 8),
);
const visibleSynapses = computed(() =>
  synapseFilter.value
    ? synapses.value.filter((link) => link.relationType === synapseFilter.value)
    : synapses.value,
);
const graphEdgeCount = computed(() => visibleSynapses.value.length);
const noteSynapses = computed(() => {
  const id = selectedNoteId.value;
  if (!id) return [];
  return synapses.value.flatMap((link) => {
    const outgoing = link.sourceId === id;
    const incoming = link.targetId === id;
    if (!outgoing && !incoming) return [];
    const otherId = outgoing ? link.targetId : link.sourceId;
    const other = allNotes.value.find((note) => note.id === otherId);
    return [{
      id: link.id,
      otherId,
      title: other?.title || otherId,
      direction: outgoing ? "Sale" : "Entra",
      relationType: link.relationType,
      origin: link.origin,
    }];
  });
});
const unresolvedLinks = computed(() => {
  if (!activeNote.value) return [];
  return unresolvedNoteLinks(activeNote.value, activeContent.value, allNotes.value);
});
const linkTargets = computed(() =>
  allNotes.value.filter((note) => note.id !== selectedNoteId.value),
);
const saveLabel = computed(() => {
  if (conflictChoice.value?.missing) return "Missing on disk";
  if (conflictChoice.value) return "Changed outside";
  if (saveState.value === "saving") return "Saving…";
  if (saveState.value === "error") return "Couldn't save";
  return "Saved";
});
const otherWorkspaces = computed(() =>
  recentWorkspaces.value.filter((path) => path !== workspacePath.value),
);
const moveFolderChoices = computed(() => {
  const source = moveFolderFrom.value;
  if (!source) return [];
  return folderPaths.value.filter((path) => path !== source && !path.startsWith(`${source}/`));
});
const workspaceName = computed(
  () => workspacePath.value.split(/[\\/]/).filter(Boolean).pop() || "Elegir carpeta",
);
const effectiveTheme = computed(() =>
  appearance.value === "system" ? systemTheme.value : appearance.value,
);
const searchShortcut = navigator.userAgent.includes("Mac") ? "⌘ K" : "Ctrl K";
const newNoteShortcut = navigator.userAgent.includes("Mac") ? "⌘ N" : "Ctrl N";
const editorFontFamilies: Record<EditorFont, string> = {
  mackinac: '"P22 Mackinac Pro", "Iowan Old Style", Palatino, Georgia, serif',
  system: '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
  sans: 'Arial, "Helvetica Neue", sans-serif',
  serif: 'Georgia, "Times New Roman", serif',
  mono: '"SFMono-Regular", Consolas, "Liberation Mono", monospace',
};

function displayError(error: unknown) {
  errorMessage.value = error instanceof Error ? error.message : String(error);
}

function bytesToBase64(bytes: Uint8Array) {
  let binary = "";
  const chunkSize = 8192;
  for (let index = 0; index < bytes.length; index += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(index, index + chunkSize));
  }
  return btoa(binary);
}

async function saveImageFile(file: File, overwrite: boolean) {
  if (!file.type.startsWith("image/") || !selectedNoteId.value) {
    throw new Error(`“${file.name}” no es un archivo de imagen.`);
  }
  const encoded = bytesToBase64(new Uint8Array(await file.arrayBuffer()));
  return invoke<string>("save_attachment", {
    workspace: workspacePath.value,
    noteId: selectedNoteId.value,
    fileName: file.name,
    bytesBase64: encoded,
    overwrite,
  });
}

const handleImageUpload: UploadImgEvent = (files, callback) => {
  if (!files.length || !workspacePath.value || !selectedNoteId.value) return;
  void (async () => {
    const uploaded = [];
    for (const file of files) {
      try {
        const url = await saveImageFile(file, false);
        uploaded.push({ url, alt: file.name, title: file.name });
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        if (!message.includes("Ya existe un adjunto") || !window.confirm(`“${file.name}” ya existe. ¿Reemplazar el archivo?`)) {
          throw error;
        }
        const url = await saveImageFile(file, true);
        uploaded.push({ url, alt: file.name, title: file.name });
      }
    }
    callback(uploaded);
  })().catch(displayError);
};

function applyAppearance() {
  const dark = effectiveTheme.value === "dark";
  const selectedAccent =
    accentOptions.find((option) => option.value === accent.value) ?? accentOptions[0];
  const root = document.documentElement;
  root.dataset.theme = effectiveTheme.value;
  root.style.setProperty("--accent", dark ? selectedAccent.dark : selectedAccent.light);
  root.style.setProperty("--accent-foreground", dark ? "#171717" : "#fff");
  root.style.setProperty(
    "--accent-soft",
    dark ? selectedAccent.softDark : selectedAccent.softLight,
  );
  root.style.setProperty("--note-font-family", editorFontFamilies[editorFont.value]);
  root.style.setProperty("--note-font-size", `${editorFontSize.value}px`);
}

function persistPreferences() {
  try {
    localStorage.setItem(
      preferenceKey,
      JSON.stringify({
        appearance: appearance.value,
        editorFont: editorFont.value,
        editorFontSize: editorFontSize.value,
        accent: accent.value,
      }),
    );
  } catch (error) {
    displayError(error);
  }
}

function handleSystemThemeChanged(event: MediaQueryListEvent) {
  systemTheme.value = event.matches ? "dark" : "light";
}

async function initializeTheme() {
  const mediaQuery = window.matchMedia("(prefers-color-scheme: dark)");
  systemTheme.value = mediaQuery.matches ? "dark" : "light";
  if (!isTauri()) {
    systemMediaQuery = mediaQuery;
    systemMediaQuery.addEventListener("change", handleSystemThemeChanged);
    return;
  }
  try {
    const nativeWindow = getCurrentWindow();
    systemTheme.value = (await nativeWindow.theme()) ?? systemTheme.value;
    unlistenThemeChange = await nativeWindow.onThemeChanged(({ payload }) => {
      systemTheme.value = payload;
    });
    await nativeWindow.setTheme(appearance.value === "system" ? null : appearance.value);
  } catch (error) {
    displayError(error);
  }
}

function handleEditorChange(content: string) {
  if (activeContent.value !== content) activeContent.value = content;
}

function resetPreferences() {
  appearance.value = defaultPreferences.appearance;
  editorFont.value = defaultPreferences.editorFont;
  editorFontSize.value = defaultPreferences.editorFontSize;
  accent.value = defaultPreferences.accent;
}

async function refreshNotes() {
  if (!workspacePath.value) return;
  const request = ++searchRequest;
  const query = searchQuery.value.trim();
  try {
    const result = query
      ? await invoke<NoteSummary[]>("search_notes", {
          workspace: workspacePath.value,
          query,
          tags: selectedTags.value,
          priority: selectedPriority.value,
        })
      : await invoke<NoteSummary[]>("list_notes", {
          workspace: workspacePath.value,
          query: "",
        });
    if (request === searchRequest) {
      notes.value = result;
      if (!searchQuery.value.trim()) {
        allNotes.value = result;
        totalNotes.value = result.length;
      }
      const currentNote = result.find((note) => note.id === selectedNoteId.value);
      if (currentNote) activeNote.value = currentNote;
    }
  } catch (error) {
    if (request === searchRequest) displayError(error);
  }
}

async function refreshFolders() {
  if (!workspacePath.value) return;
  folderPaths.value = await invoke<string[]>("list_folders", {
    workspace: workspacePath.value,
  });
}

async function refreshAllNotes() {
  if (!workspacePath.value) return;
  const result = await invoke<NoteSummary[]>("list_notes", {
    workspace: workspacePath.value,
    query: "",
  });
  allNotes.value = result;
  totalNotes.value = result.length;
}

async function refreshSynapses() {
  if (!workspacePath.value) return;
  synapses.value = await invoke<SynapseRecord[]>("list_synapses", {
    workspace: workspacePath.value,
  });
}

function relationLabel(type: string) {
  return relationTypes.find((item) => item.id === type)?.label ?? type;
}

function originLabel(origin: string) {
  if (origin === "manual") return "Manual";
  if (origin === "wikilink") return "En el Markdown";
  if (origin === "ai") return "Sugerida";
  return "Importada";
}

async function reloadGraph() {
  if (!workspacePath.value) return;
  graphLoading.value = true;
  graphError.value = "";
  try {
    await flushSave();
    await refreshAllNotes();
    graphNotes.value = allNotes.value;
    await refreshSynapses();
  } catch (error) {
    graphError.value = error instanceof Error ? error.message : String(error);
  } finally {
    graphLoading.value = false;
  }
}

async function addManualSynapse() {
  if (!workspacePath.value || !selectedNoteId.value || !newRelationTarget.value) return;
  try {
    await invoke("add_synapse", {
      workspace: workspacePath.value,
      source: selectedNoteId.value,
      target: newRelationTarget.value,
      relationType: newRelationType.value,
    });
    newRelationTarget.value = "";
    linkComposerOpen.value = false;
    await refreshSynapses();
  } catch (error) {
    displayError(error);
  }
}

async function removeManualSynapse(id: string) {
  if (!workspacePath.value) return;
  try {
    await invoke("remove_synapse", { workspace: workspacePath.value, id });
    await refreshSynapses();
  } catch (error) {
    displayError(error);
  }
}

async function liftOrganizationalMetadata() {
  if (!workspacePath.value || !isTauri()) return;
  const dirty = Boolean(selectedNoteId.value && activeContent.value !== acknowledgedContent.value);
  const lifted = await invoke<LiftedNote[]>("lift_note_metadata", {
    workspace: workspacePath.value,
    skip: dirty ? selectedNoteId.value : "",
  });
  const open = lifted.find((item) => item.id === selectedNoteId.value);
  if (!open || activeContent.value !== acknowledgedContent.value) return;
  loadingNote.value = true;
  activeContent.value = open.content;
  acknowledgedContent.value = open.content;
  lastWrittenContent.value = open.content;
  loadingNote.value = false;
}

function openGraphView() {
  graphViewOpen.value = true;
  void reloadGraph();
}

function openGraphNoteById(id: string) {
  const note = graphNotes.value.find((item) => item.id === id);
  if (note) void openGraphNote(note);
}

async function openGraphNote(note: NoteSummary) {
  graphViewOpen.value = false;
  selectedFolder.value = note.folder || null;
  searchQuery.value = "";
  await selectNote(note.id);
}

function handleEditorLinkClick(event: MouseEvent) {
  if (!(event.target instanceof Element) || !activeNote.value) return;
  const anchor = event.target.closest("a");
  const href = anchor?.getAttribute("href");
  if (!anchor || !href) return;
  const noteId = resolveNoteLink(
    activeNote.value,
    href,
    anchor.textContent ?? "",
    allNotes.value,
  );
  const note = allNotes.value.find((candidate) => candidate.id === noteId);
  if (!note) return;
  event.preventDefault();
  void openGraphNote(note);
}

function queueSave(noteId: string, content: string): Promise<void> {
  const nextSave = saveQueue.catch(() => undefined).then(async () => {
    if (conflictChoice.value || selectedNoteId.value !== noteId) return;
    saveState.value = "saving";
    try {
      await invoke("write_note", {
        workspace: workspacePath.value,
        id: noteId,
        content,
      });
      lastWrittenContent.value = content;
      if (selectedNoteId.value === noteId && activeContent.value === content) {
        acknowledgedContent.value = content;
        saveState.value = "saved";
        errorMessage.value = "";
      }
      await refreshNotes();
    } catch (error) {
      if (selectedNoteId.value === noteId) saveState.value = "error";
      displayError(error);
      throw error;
    }
  });
  saveQueue = nextSave;
  return nextSave;
}

function scheduleSave(content: string) {
  if (loadingNote.value || !selectedNoteId.value || conflictChoice.value) return;
  if (content === acknowledgedContent.value) {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (saveState.value !== "error") saveState.value = "saved";
    return;
  }
  if (saveTimer) clearTimeout(saveTimer);
  const noteId = selectedNoteId.value;
  saveState.value = "saving";
  saveTimer = setTimeout(() => {
    saveTimer = null;
    void queueSave(noteId, content).catch(() => undefined);
  }, 550);
}

async function flushSave() {
  if (conflictChoice.value) return;
  if (saveTimer) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  if (selectedNoteId.value && activeContent.value !== acknowledgedContent.value) {
    await queueSave(selectedNoteId.value, activeContent.value);
  }
  await saveQueue.catch(() => undefined);
}

function rememberOpenWorkspace(path: string) {
  recentWorkspaces.value = rememberWorkspace(recentWorkspaces.value, path);
  localStorage.setItem("cerebelo.workspaces", JSON.stringify(recentWorkspaces.value));
}

function retargetOpenNote(previousPath: string, renamedPath: string) {
  if (
    selectedFolder.value === previousPath ||
    selectedFolder.value?.startsWith(`${previousPath}/`)
  ) {
    selectedFolder.value = renamedPath + (selectedFolder.value?.slice(previousPath.length) ?? "");
  }
  if (selectedNoteId.value?.startsWith(`${previousPath}/`)) {
    selectedNoteId.value = `${renamedPath}${selectedNoteId.value.slice(previousPath.length)}`;
  }
  if (activeNote.value?.id.startsWith(`${previousPath}/`)) {
    const suffix = activeNote.value.id.slice(previousPath.length);
    const folderSuffix = activeNote.value.folder.startsWith(previousPath)
      ? activeNote.value.folder.slice(previousPath.length)
      : "";
    activeNote.value = {
      ...activeNote.value,
      id: `${renamedPath}${suffix}`,
      folder: `${renamedPath}${folderSuffix}`,
    };
  }
}

async function selectNote(id: string) {
  graphViewOpen.value = false;
  if (id === selectedNoteId.value) return;
  try {
    await flushSave();
    loading.value = true;
    const content = await invoke<string>("read_note", {
      workspace: workspacePath.value,
      id,
    });
    loadingNote.value = true;
    selectedNoteId.value = id;
    activeNote.value =
      notes.value.find((note) => note.id === id) ??
      allNotes.value.find((note) => note.id === id) ?? {
        id,
        folder: id.includes("/") ? id.slice(0, id.lastIndexOf("/")) : "",
        title: content.match(/^#\s+(.+)$/m)?.[1]?.trim() || id.replace(/\.md$/i, ""),
        preview: "",
        modifiedAt: Math.floor(Date.now() / 1000),
        tags: [],
        priority: null,
        status: null,
        created: null,
        updated: null,
        frontmatterValid: true,
      };
    activeContent.value = content;
    acknowledgedContent.value = content;
    lastWrittenContent.value = content;
    saveState.value = "saved";
    editorMode.value = "split";
    errorMessage.value = "";
    loadingNote.value = false;
    rememberRecentNote(id);
    if (!browsingHistory) pushHistory(id);
  } catch (error) {
    loadingNote.value = false;
    displayError(error);
  } finally {
    loading.value = false;
  }
}

async function selectFolder(folder: string | null) {
  if (suppressFolderClick) return;
  try {
    graphViewOpen.value = false;
    await flushSave();
    selectedFolder.value = folder;
    const firstNote = visibleNotes.value[0];
    if (firstNote) {
      await selectNote(firstNote.id);
      return;
    }
    selectedNoteId.value = null;
    activeNote.value = null;
    activeContent.value = "";
  } catch (error) {
    displayError(error);
  }
}

async function activateWorkspace(path: string) {
  await flushSave();
  workspacePath.value = path;
  localStorage.setItem("cerebelo.workspace", path);
  rememberOpenWorkspace(path);
  graphViewOpen.value = false;
  graphNotes.value = [];
  totalNotes.value = 0;
  allNotes.value = [];
  folderPaths.value = [];
  selectedFolder.value = null;
  selectedNoteId.value = null;
  activeNote.value = null;
  activeContent.value = "";
  acknowledgedContent.value = "";
  lastWrittenContent.value = "";
  saveState.value = "saved";
  conflictChoice.value = null;
  searchQuery.value = "";
  selectedTags.value = [];
  selectedPriority.value = "";
  noteHistory.value = [];
  historyIndex.value = -1;
  recentNoteIds.value = readRecentNoteIds(path);
  errorMessage.value = "";
  workspaceMenuOpen.value = false;
  await refreshFolders();
  await syncSearchIndex();
  await refreshNotes();
  if (isTauri()) await invoke("watch_workspace", { workspace: path });
  if (visibleNotes.value[0]) await selectNote(visibleNotes.value[0].id);
}

async function chooseWorkspace() {
  workspaceMenuOpen.value = false;
  try {
    const selection = await open({
      directory: true,
      multiple: false,
      title: "Elige la carpeta de tus notas Markdown",
    });
    if (typeof selection !== "string") return;
    await activateWorkspace(selection);
  } catch (error) {
    displayError(error);
  }
}

async function openRecentWorkspace(path: string) {
  workspaceMenuOpen.value = false;
  try {
    await activateWorkspace(path);
  } catch (error) {
    displayError(error);
  }
}

function openNewWorkspaceDialog() {
  workspaceMenuOpen.value = false;
  newWorkspaceName.value = "";
  newWorkspaceOpen.value = true;
}

async function submitNewWorkspace() {
  const name = newWorkspaceName.value.trim();
  if (!name || newWorkspaceBusy.value) return;
  newWorkspaceBusy.value = true;
  try {
    const parent = await open({
      directory: true,
      multiple: false,
      title: "Elige dónde crear el espacio",
    });
    if (typeof parent !== "string") return;
    const created = await invoke<string>("create_workspace", { parent, name });
    newWorkspaceOpen.value = false;
    await activateWorkspace(created);
  } catch (error) {
    displayError(error);
  } finally {
    newWorkspaceBusy.value = false;
  }
}

async function createNote() {
  if (!workspacePath.value) return;
  try {
    await flushSave();
    const note = await invoke<NoteSummary>("create_note", {
      workspace: workspacePath.value,
      folder: selectedFolder.value ?? "",
      title: "Nueva nota",
    });
    searchQuery.value = "";
    await refreshNotes();
    await selectNote(note.id);
  } catch (error) {
    displayError(error);
  }
}

const dragGhost = ref<{ x: number; y: number; title: string } | null>(null);
let noteDrag: {
  pointerId: number;
  note: NoteSummary;
  startX: number;
  startY: number;
  moved: boolean;
} | null = null;
let suppressNoteClick = false;
let suppressFolderClick = false;

function endNoteDragListeners() {
  window.removeEventListener("pointermove", handleNoteDragMove);
  window.removeEventListener("pointerup", handleNoteDragEnd);
  window.removeEventListener("pointercancel", handleNoteDragEnd);
}

function folderUnderPointer(x: number, y: number) {
  const element = document.elementFromPoint(x, y);
  const target = element instanceof Element ? element.closest("[data-drop-folder]") : null;
  if (!(target instanceof HTMLElement) || target.dataset.dropFolder === undefined) return null;
  return target.dataset.dropFolder;
}

function beginNoteDrag(event: PointerEvent, note: NoteSummary) {
  if (event.button !== 0) return;
  endNoteDragListeners();
  noteDrag = {
    pointerId: event.pointerId,
    note,
    startX: event.clientX,
    startY: event.clientY,
    moved: false,
  };
  window.addEventListener("pointermove", handleNoteDragMove);
  window.addEventListener("pointerup", handleNoteDragEnd);
  window.addEventListener("pointercancel", handleNoteDragEnd);
}

function handleNoteDragMove(event: PointerEvent) {
  if (!noteDrag || event.pointerId !== noteDrag.pointerId) return;
  const dx = event.clientX - noteDrag.startX;
  const dy = event.clientY - noteDrag.startY;
  if (!noteDrag.moved && dx * dx + dy * dy < 100) return;
  noteDrag.moved = true;
  draggingNoteId.value = noteDrag.note.id;
  dragGhost.value = { x: event.clientX, y: event.clientY, title: noteDrag.note.title };
  dragOverFolder.value = folderUnderPointer(event.clientX, event.clientY);
}

function handleNoteDragEnd(event: PointerEvent) {
  if (!noteDrag || event.pointerId !== noteDrag.pointerId) return;
  const drag = noteDrag;
  const folder = drag.moved ? folderUnderPointer(event.clientX, event.clientY) : null;
  noteDrag = null;
  endNoteDragListeners();
  draggingNoteId.value = null;
  dragOverFolder.value = null;
  dragGhost.value = null;
  if (drag.moved) {
    suppressNoteClick = true;
    suppressFolderClick = true;
    setTimeout(() => {
      suppressNoteClick = false;
      suppressFolderClick = false;
    }, 0);
  }
  if (folder === null) return;
  void moveNoteToFolder(drag.note.id, folder);
}

function handleNoteClick(noteId: string) {
  if (suppressNoteClick) {
    suppressNoteClick = false;
    return;
  }
  void selectNote(noteId);
}

function cancelNoteDrag() {
  if (!noteDrag && !dragGhost.value) return;
  noteDrag = null;
  endNoteDragListeners();
  draggingNoteId.value = null;
  dragOverFolder.value = null;
  dragGhost.value = null;
}

async function moveNoteToFolder(noteId: string, folder: string) {
  const note =
    allNotes.value.find((candidate) => candidate.id === noteId) ??
    notes.value.find((candidate) => candidate.id === noteId);
  if (!note || note.folder === folder) return;
  try {
    await flushSave();
    await saveQueue;
    const movedNote = await invoke<NoteSummary>("move_note", {
      workspace: workspacePath.value,
      id: note.id,
      folder,
    });
    const wasActive = selectedNoteId.value === note.id;
    selectedFolder.value = folder || null;
    if (wasActive) {
      selectedNoteId.value = movedNote.id;
      activeNote.value = movedNote;
    }
    searchQuery.value = "";
    await refreshAllNotes();
    await refreshNotes();
    await refreshFolders();
    if (graphViewOpen.value) await reloadGraph();
    if (!wasActive) await selectNote(movedNote.id);
  } catch (error) {
    displayError(error);
  }
}

function startRenameNote(note: NoteSummary) {
  closeContextMenus();
  renameTarget.value = { kind: "note", id: note.id, currentName: note.title };
  renameValue.value = note.title;
  renameError.value = "";
}

function startRenameFolder(path: string) {
  closeContextMenus();
  const segments = path.split("/");
  renameTarget.value = {
    kind: "folder",
    path,
    currentName: segments[segments.length - 1] || path,
  };
  renameValue.value = segments[segments.length - 1] || path;
  renameError.value = "";
}

function closeRenameDialog() {
  if (renameBusy.value) return;
  renameTarget.value = null;
  renameError.value = "";
}

async function submitRename() {
  const target = renameTarget.value;
  const name = renameValue.value.trim();
  if (!target || !name || renameBusy.value) return;
  renameBusy.value = true;
  renameError.value = "";
  try {
    await flushSave();
    await saveQueue;
    if (target.kind === "note") {
      const renamed = await invoke<NoteSummary>("rename_note", {
        workspace: workspacePath.value,
        id: target.id,
        title: name,
      });
      renameTarget.value = null;
      loadingNote.value = true;
      selectedNoteId.value = renamed.id;
      activeNote.value = renamed;
      activeContent.value = await invoke<string>("read_note", {
        workspace: workspacePath.value,
        id: renamed.id,
      });
      acknowledgedContent.value = activeContent.value;
      lastWrittenContent.value = activeContent.value;
      saveState.value = "saved";
      loadingNote.value = false;
      searchQuery.value = "";
    } else {
      const previousPath = target.path;
      const renamedPath = await invoke<string>("rename_folder", {
        workspace: workspacePath.value,
        folder: previousPath,
        name,
      });
      renameTarget.value = null;
      retargetOpenNote(previousPath, renamedPath);
    }
    await refreshFolders();
    await refreshAllNotes();
    await refreshNotes();
    if (graphViewOpen.value) await reloadGraph();
  } catch (error) {
    loadingNote.value = false;
    if (renameTarget.value) {
      renameError.value = error instanceof Error ? error.message : String(error);
    } else {
      displayError(error);
    }
  } finally {
    renameBusy.value = false;
  }
}

function openFolderDialog() {
  folderName.value = "";
  folderDialogOpen.value = true;
}

async function createFolder() {
  if (!workspacePath.value || !folderName.value.trim()) return;
  try {
    await flushSave();
    const path = await invoke<string>("create_folder", {
      workspace: workspacePath.value,
      parent: selectedFolder.value ?? "",
      name: folderName.value.trim(),
    });
    await refreshFolders();
    selectedFolder.value = path;
    selectedNoteId.value = null;
    activeNote.value = null;
    activeContent.value = "";
    folderDialogOpen.value = false;
    folderName.value = "";
    errorMessage.value = "";
  } catch (error) {
    displayError(error);
  }
}

function openNoteContextMenu(event: MouseEvent, note: NoteSummary) {
  const width = 190;
  const height = 170;
  folderContextMenu.value = null;
  noteContextMenu.value = {
    note,
    x: Math.min(event.clientX, window.innerWidth - width - 8),
    y: Math.min(event.clientY, window.innerHeight - height - 8),
  };
}

function closeNoteContextMenu() {
  noteContextMenu.value = null;
}

function beginMoveFolder(path: string) {
  closeFolderContextMenu();
  moveFolderFrom.value = path;
  moveFolderDestination.value = "";
}

async function submitMoveFolder() {
  const source = moveFolderFrom.value;
  if (!source || moveFolderBusy.value) return;
  moveFolderBusy.value = true;
  try {
    await flushSave();
    const renamedPath = await invoke<string>("move_folder", {
      workspace: workspacePath.value,
      folder: source,
      destination: moveFolderDestination.value,
    });
    retargetOpenNote(source, renamedPath);
    moveFolderFrom.value = null;
    await refreshFolders();
    await refreshAllNotes();
    await refreshNotes();
    if (graphViewOpen.value) await reloadGraph();
  } catch (error) {
    displayError(error);
  } finally {
    moveFolderBusy.value = false;
  }
}

function openFolderContextMenu(event: MouseEvent, path: string) {
  const width = 220;
  const height = 210;
  noteContextMenu.value = null;
  folderContextMenu.value = {
    path,
    x: Math.min(event.clientX, window.innerWidth - width - 8),
    y: Math.min(event.clientY, window.innerHeight - height - 8),
  };
}

function closeFolderContextMenu() {
  folderContextMenu.value = null;
}

function closeContextMenus() {
  closeNoteContextMenu();
  closeFolderContextMenu();
  workspaceMenuOpen.value = false;
}

function queueExternalRefresh(paths: string[]) {
  if (externalRefreshTimer) clearTimeout(externalRefreshTimer);
  externalRefreshTimer = setTimeout(() => {
    externalRefreshTimer = null;
    void applyExternalChanges(paths);
  }, 300);
}

async function applyExternalChanges(paths: string[]) {
  if (!workspacePath.value) return;
  await syncSearchIndex().catch(() => undefined);
  await refreshFolders().catch(displayError);
  await refreshNotes().catch(() => undefined);
  if (conflictChoice.value) return;
  const openId = selectedNoteId.value;
  if (!openId || !paths.includes(openId)) return;
  try {
    const disk = await invoke<string>("read_note", {
      workspace: workspacePath.value,
      id: openId,
    });
    const decision = decideExternalEdit(
      activeContent.value,
      acknowledgedContent.value,
      lastWrittenContent.value,
      disk,
    );
    if (decision === "reload") {
      loadingNote.value = true;
      activeContent.value = disk;
      acknowledgedContent.value = disk;
      lastWrittenContent.value = disk;
      saveState.value = "saved";
      loadingNote.value = false;
    } else if (decision === "ask") {
      if (saveTimer) {
        clearTimeout(saveTimer);
        saveTimer = null;
      }
      conflictChoice.value = { disk, missing: false };
    }
  } catch {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (activeContent.value === acknowledgedContent.value) {
      selectedNoteId.value = null;
      activeNote.value = null;
      activeContent.value = "";
      acknowledgedContent.value = "";
      lastWrittenContent.value = "";
      saveState.value = "saved";
      return;
    }
    conflictChoice.value = { disk: "", missing: true };
  }
}

async function reloadFromDisk() {
  const choice = conflictChoice.value;
  if (!choice || choice.missing) {
    conflictChoice.value = null;
    selectedNoteId.value = null;
    activeNote.value = null;
    activeContent.value = "";
    acknowledgedContent.value = "";
    lastWrittenContent.value = "";
    saveState.value = "saved";
    return;
  }
  loadingNote.value = true;
  activeContent.value = choice.disk;
  acknowledgedContent.value = choice.disk;
  lastWrittenContent.value = choice.disk;
  saveState.value = "saved";
  conflictChoice.value = null;
  loadingNote.value = false;
}

async function keepLocalEdits() {
  if (!conflictChoice.value || !selectedNoteId.value) return;
  conflictChoice.value = null;
  await queueSave(selectedNoteId.value, activeContent.value);
}

function handleWindowClose(event: { preventDefault: () => void }) {
  if (closingWindow) return;
  event.preventDefault();
  void (async () => {
    if (conflictChoice.value) return;
    try {
      await flushSave();
      if (saveState.value === "error") return;
      closingWindow = true;
      await getCurrentWindow().destroy();
    } catch (error) {
      displayError(error);
    }
  })();
}

async function openContextFolder() {
  const path = folderContextMenu.value?.path;
  closeFolderContextMenu();
  if (path) await selectFolder(path);
}

function createSubfolderFromContext() {
  const path = folderContextMenu.value?.path;
  closeFolderContextMenu();
  if (!path) return;
  selectedFolder.value = path;
  openFolderDialog();
}

function deleteContextFolder() {
  const path = folderContextMenu.value?.path;
  closeFolderContextMenu();
  if (!path) return;
  errorMessage.value = "";
  pendingDeleteFolder.value = path;
}

function cancelFolderDeletion() {
  if (folderDeleteBusy.value) return;
  pendingDeleteFolder.value = null;
}

async function confirmFolderDeletion() {
  const path = pendingDeleteFolder.value;
  if (!path || folderDeleteBusy.value) return;
  try {
    folderDeleteBusy.value = true;
    await flushSave();
    await saveQueue;
    await invoke("delete_folder", {
      workspace: workspacePath.value,
      folder: path,
    });
    pendingDeleteFolder.value = null;
    const activeNoteWasDeleted = selectedNoteId.value?.startsWith(`${path}/`) ?? false;
    if (activeNoteWasDeleted) {
      selectedNoteId.value = null;
      activeNote.value = null;
      activeContent.value = "";
      acknowledgedContent.value = "";
      lastWrittenContent.value = "";
      saveState.value = "saved";
    }
    await refreshFolders();
    const refreshedNotes = await invoke<NoteSummary[]>("list_notes", {
      workspace: workspacePath.value,
      query: "",
    });
    allNotes.value = refreshedNotes;
    totalNotes.value = refreshedNotes.length;
    if (selectedFolder.value === path || selectedFolder.value?.startsWith(`${path}/`)) {
      const parent = path.split("/").slice(0, -1).join("/");
      selectedFolder.value = parent && folderPaths.value.includes(parent) ? parent : null;
    }
    await refreshNotes();
    if (activeNoteWasDeleted && visibleNotes.value[0]) {
      await selectNote(visibleNotes.value[0].id);
    }
    if (graphViewOpen.value) await reloadGraph();
  } catch (error) {
    displayError(error);
  } finally {
    folderDeleteBusy.value = false;
  }
}

async function openContextNote() {
  const note = noteContextMenu.value?.note;
  closeNoteContextMenu();
  if (note) await selectNote(note.id);
}

async function copyContextNoteLink() {
  const note = noteContextMenu.value?.note;
  if (!note) return;
  try {
    await navigator.clipboard.writeText(`[${note.title}](${note.id})`);
    closeNoteContextMenu();
  } catch (error) {
    displayError(error);
  }
}

async function deleteContextNote() {
  const note = noteContextMenu.value?.note;
  closeNoteContextMenu();
  if (!note) return;
  await selectNote(note.id);
  await deleteNote();
}

async function deleteNote() {
  const note = selectedNote.value;
  if (!note || !window.confirm(`¿Eliminar “${note.title}”? Esta acción no se puede deshacer.`)) {
    return;
  }
  try {
    await flushSave();
    await invoke("delete_note", {
      workspace: workspacePath.value,
      id: note.id,
    });
    selectedNoteId.value = null;
    activeNote.value = null;
    activeContent.value = "";
    acknowledgedContent.value = "";
    lastWrittenContent.value = "";
    saveState.value = "saved";
    await refreshNotes();
    if (visibleNotes.value[0]) await selectNote(visibleNotes.value[0].id);
  } catch (error) {
    displayError(error);
  }
}

async function deleteFromMenu() {
  actionsMenuOpen.value = false;
  await deleteNote();
}

function recentNotesKey(path: string) {
  return `cerebelo.recent-notes.${path}`;
}

function readRecentNoteIds(path: string): string[] {
  try {
    const stored = JSON.parse(localStorage.getItem(recentNotesKey(path)) ?? "[]") as unknown;
    if (!Array.isArray(stored)) return [];
    return stored.filter((item): item is string => typeof item === "string").slice(0, 12);
  } catch {
    return [];
  }
}

function rememberRecentNote(id: string) {
  if (!workspacePath.value) return;
  const next = [id, ...recentNoteIds.value.filter((item) => item !== id)].slice(0, 12);
  recentNoteIds.value = next;
  localStorage.setItem(recentNotesKey(workspacePath.value), JSON.stringify(next));
}

function pushHistory(id: string) {
  const trimmed = noteHistory.value.slice(0, historyIndex.value + 1);
  if (trimmed[trimmed.length - 1] === id) {
    historyIndex.value = trimmed.length - 1;
    return;
  }
  trimmed.push(id);
  if (trimmed.length > 50) trimmed.shift();
  noteHistory.value = trimmed;
  historyIndex.value = trimmed.length - 1;
}

async function travelHistory(offset: number) {
  const next = historyIndex.value + offset;
  const id = noteHistory.value[next];
  if (!id) return;
  browsingHistory = true;
  historyIndex.value = next;
  try {
    await selectNote(id);
  } finally {
    browsingHistory = false;
  }
}

async function syncSearchIndex() {
  if (!workspacePath.value || !isTauri()) return;
  await liftOrganizationalMetadata();
  await invoke("sync_index", { workspace: workspacePath.value });
  await refreshSynapses().catch(() => undefined);
}

async function rebuildSearchIndex() {
  if (!workspacePath.value) return;
  paletteOpen.value = false;
  try {
    await invoke("rebuild_index", { workspace: workspacePath.value });
    await refreshAllNotes();
    await refreshNotes();
  } catch (error) {
    displayError(error);
  }
}

function patchListedNote(id: string, patch: Partial<NoteSummary>) {
  const apply = (list: NoteSummary[]) =>
    list.map((note) => (note.id === id ? { ...note, ...patch } : note));
  notes.value = apply(notes.value);
  allNotes.value = apply(allNotes.value);
  if (activeNote.value?.id === id) activeNote.value = { ...activeNote.value, ...patch };
}

async function applyMetadata(tags: string[], priority: string, status: string) {
  const note = selectedNote.value;
  if (!note || metadataBusy.value) return;
  metadataBusy.value = true;
  try {
    const updated = await invoke<NoteSummary>("set_note_metadata", {
      workspace: workspacePath.value,
      id: note.id,
      tags,
      priority,
      status,
    });
    statusDraft.value = updated.status ?? "";
    patchListedNote(note.id, {
      tags: updated.tags,
      priority: updated.priority,
      status: updated.status,
      created: updated.created,
      updated: updated.updated,
    });
  } catch (error) {
    displayError(error);
  } finally {
    metadataBusy.value = false;
  }
}

async function addTag() {
  const note = selectedNote.value;
  const draft = tagDraft.value.trim();
  if (!note || !draft) return;
  tagDraft.value = "";
  await applyMetadata([...note.tags, draft], note.priority ?? "", statusDraft.value);
}

async function openTagField() {
  tagFieldOpen.value = true;
  await nextTick();
  tagInput.value?.focus();
}

async function commitTag() {
  await addTag();
  tagFieldOpen.value = false;
}

async function openStatusField() {
  statusFieldOpen.value = true;
  await nextTick();
  statusInput.value?.focus();
}

async function removeTag(tag: string) {
  const note = selectedNote.value;
  if (!note) return;
  await applyMetadata(
    note.tags.filter((item) => item !== tag),
    note.priority ?? "",
    statusDraft.value,
  );
}

function setNotePriority(value: string) {
  const note = selectedNote.value;
  if (!note) return;
  void applyMetadata(note.tags, value, statusDraft.value);
}

function onStatusChange(event: Event) {
  const note = selectedNote.value;
  const value = event.target instanceof HTMLInputElement ? event.target.value : "";
  statusDraft.value = value;
  if (!note) return;
  void applyMetadata(note.tags, note.priority ?? "", value);
}

function toggleTagFilter(tag: string) {
  selectedTags.value = selectedTags.value.includes(tag)
    ? selectedTags.value.filter((item) => item !== tag)
    : [...selectedTags.value, tag];
}

async function renameTagFromPalette() {
  paletteOpen.value = false;
  const from = window.prompt("Etiqueta que quieres renombrar", selectedTags.value[0] ?? "");
  if (!from) return;
  const to = window.prompt(`Nuevo nombre para “${from.trim()}”`, from.trim());
  if (!to || to.trim().toLowerCase() === from.trim().toLowerCase()) return;
  try {
    await flushSave();
    await invoke("rename_tag", {
      workspace: workspacePath.value,
      from,
      to,
    });
    await refreshAllNotes();
    await refreshNotes();
  } catch (error) {
    displayError(error);
  }
}

function defaultAiModel(provider: AiProvider) {
  return provider === "openai" ? "gpt-5.4" : "deepseek-flash";
}

function applyAiSettings(settings: AiSettings) {
  aiProvider.value = settings.provider === "openai" ? "openai" : "deepseek";
  aiModel.value = settings.model || defaultAiModel(aiProvider.value);
  aiHasKey.value = settings.hasKey;
  aiKeyHint.value = settings.keyHint;
  aiRevision.value += 1;
}

async function refreshAiSettings() {
  if (!isTauri()) return;
  try {
    applyAiSettings(await loadAiSettings());
    aiSettingsError.value = "";
  } catch (error) {
    aiSettingsError.value = agentError(error);
  }
}

function onAiProviderInput(event: Event) {
  const value = (event.target as HTMLSelectElement).value;
  if (value === "openai" || value === "deepseek") onAiProviderChange(value);
}

function onAiProviderChange(provider: AiProvider) {
  const previousDefaults = aiProvider.value === "openai"
    ? ["gpt-5.4"]
    : ["deepseek-flash", "deepseek-v4-pro"];
  aiProvider.value = provider;
  if (!aiModel.value.trim() || previousDefaults.includes(aiModel.value)) {
    aiModel.value = defaultAiModel(provider);
  }
}

async function persistAiSettings() {
  if (!isTauri()) return;
  aiSaving.value = true;
  aiSettingsError.value = "";
  try {
    applyAiSettings(await saveAiSettings(aiProvider.value, aiModel.value, aiKeyDraft.value));
    aiKeyDraft.value = "";
  } catch (error) {
    aiSettingsError.value = agentError(error);
  } finally {
    aiSaving.value = false;
  }
}

async function removeAiKey() {
  if (!isTauri()) return;
  aiSaving.value = true;
  aiSettingsError.value = "";
  try {
    applyAiSettings(await clearAiKey());
    aiKeyDraft.value = "";
  } catch (error) {
    aiSettingsError.value = agentError(error);
  } finally {
    aiSaving.value = false;
  }
}

function openAgent() {
  graphViewOpen.value = false;
  agentOpen.value = true;
}

function applyAgentEdit(markdown: string) {
  if (!selectedNoteId.value) return;
  if (conflictChoice.value) {
    errorMessage.value = "Resuelve el cambio externo antes de dejar que el agente edite.";
    return;
  }
  activeContent.value = markdown;
}

function openPalette() {
  paletteOpen.value = true;
  paletteQuery.value = "";
  paletteHits.value = [];
  paletteIndex.value = 0;
  void nextTick(() => paletteInput.value?.focus());
}

function runPaletteItem(index = paletteIndex.value) {
  const item = paletteCommands.value[index];
  if (!item) return;
  paletteOpen.value = false;
  item.run();
}

let paletteTimer: ReturnType<typeof setTimeout> | null = null;

function handleGlobalKeydown(event: KeyboardEvent) {
  if (paletteOpen.value && event.key === "ArrowDown") {
    event.preventDefault();
    paletteIndex.value = Math.min(paletteCommands.value.length - 1, paletteIndex.value + 1);
    return;
  }
  if (paletteOpen.value && event.key === "ArrowUp") {
    event.preventDefault();
    paletteIndex.value = Math.max(0, paletteIndex.value - 1);
    return;
  }
  if (paletteOpen.value && event.key === "Enter") {
    event.preventDefault();
    runPaletteItem();
    return;
  }
  if (event.key === "Escape") {
    if (paletteOpen.value) {
      paletteOpen.value = false;
      return;
    }
    if (agentOpen.value && !(event.target instanceof HTMLTextAreaElement)) {
      agentOpen.value = false;
      return;
    }
    cancelNoteDrag();
    settingsOpen.value = false;
    closeContextMenus();
    closeRenameDialog();
    cancelFolderDeletion();
    newWorkspaceOpen.value = false;
    moveFolderFrom.value = null;
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
    event.preventDefault();
    openPalette();
  }
  if ((event.metaKey || event.ctrlKey) && event.key === "[") {
    event.preventDefault();
    void travelHistory(-1);
  }
  if ((event.metaKey || event.ctrlKey) && event.key === "]") {
    event.preventDefault();
    void travelHistory(1);
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "n") {
    event.preventDefault();
    void createNote();
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "j") {
    event.preventDefault();
    if (agentOpen.value) agentOpen.value = false;
    else openAgent();
  }
  if (event.key === "Escape") folderDialogOpen.value = false;
}

function formatDate(timestamp: number) {
  return new Intl.DateTimeFormat(undefined, {
    month: "short",
    day: "numeric",
  }).format(new Date(timestamp * 1000));
}

watch(activeContent, scheduleSave, { flush: "sync" });
watch(effectiveTheme, applyAppearance, { immediate: true });
watch([editorFont, editorFontSize, accent], applyAppearance);
watch([appearance, editorFont, editorFontSize, accent], persistPreferences);
watch(appearance, (value) => {
  if (!isTauri()) return;
  void (async () => {
    const nativeWindow = getCurrentWindow();
    await nativeWindow.setTheme(value === "system" ? null : value);
    if (value === "system") {
      const currentTheme = await nativeWindow.theme();
      if (currentTheme) systemTheme.value = currentTheme;
    }
  })().catch(displayError);
});
watch(searchQuery, () => {
  if (searchTimer) clearTimeout(searchTimer);
  searchTimer = setTimeout(() => void refreshNotes(), 220);
});
watch([selectedTags, selectedPriority], () => {
  if (searchQuery.value.trim()) void refreshNotes();
}, { deep: true });
watch(
  () => selectedNote.value?.id,
  () => {
    statusDraft.value = selectedNote.value?.status ?? "";
    tagDraft.value = "";
    tagFieldOpen.value = false;
    statusFieldOpen.value = false;
    linkComposerOpen.value = false;
    newRelationTarget.value = "";
  },
);
watch(settingsOpen, (open) => {
  if (open) void refreshAiSettings();
});
watch(paletteQuery, () => {
  if (paletteTimer) clearTimeout(paletteTimer);
  paletteTimer = setTimeout(() => void refreshPaletteHits(), 180);
});

onMounted(async () => {
  window.addEventListener("keydown", handleGlobalKeydown);
  void initializeTheme();
  if (isTauri()) {
    unlistenClose = await getCurrentWindow().onCloseRequested((event) => {
      handleWindowClose(event);
    });
    unlistenFiles = await listen<string[]>("workspace-files-changed", (event) => {
      queueExternalRefresh(event.payload);
    });
  }
  if (!workspacePath.value) return;
  rememberOpenWorkspace(workspacePath.value);
  loading.value = true;
  try {
    await refreshFolders();
    recentNoteIds.value = readRecentNoteIds(workspacePath.value);
    if (isTauri()) {
      await invoke("watch_workspace", { workspace: workspacePath.value });
      await syncSearchIndex();
    }
  } catch (error) {
    displayError(error);
  }
  await refreshNotes();
  loading.value = false;
  if (visibleNotes.value[0]) await selectNote(visibleNotes.value[0].id);
});

onBeforeUnmount(() => {
  cancelNoteDrag();
  window.removeEventListener("keydown", handleGlobalKeydown);
  unlistenThemeChange?.();
  unlistenFiles?.();
  unlistenClose?.();
  systemMediaQuery?.removeEventListener("change", handleSystemThemeChanged);
  if (externalRefreshTimer) clearTimeout(externalRefreshTimer);
  if (saveTimer) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  if (
    selectedNoteId.value &&
    activeContent.value !== acknowledgedContent.value &&
    !conflictChoice.value
  ) {
    void queueSave(selectedNoteId.value, activeContent.value).catch(() => undefined);
  }
  if (searchTimer) clearTimeout(searchTimer);
  if (paletteTimer) clearTimeout(paletteTimer);
});

async function refreshPaletteHits() {
  const query = paletteQuery.value.trim();
  if (!paletteOpen.value || !workspacePath.value || !query) {
    paletteHits.value = [];
    return;
  }
  try {
    paletteHits.value = await invoke<NoteSummary[]>("search_notes", {
      workspace: workspacePath.value,
      query,
      tags: [],
      priority: "",
    });
    paletteIndex.value = 0;
  } catch (error) {
    displayError(error);
  }
}
</script>

<template>
  <div v-if="paletteOpen" class="palette-backdrop" @click="paletteOpen = false">
    <form class="command-palette" role="dialog" aria-label="Comandos" @click.stop @submit.prevent="runPaletteItem()">
      <label class="search-box palette-search">
        <Search class="search-glyph" :size="14" :stroke-width="1.8" aria-hidden="true" />
        <input ref="paletteInput" v-model="paletteQuery" placeholder="Buscar notas o comandos" aria-label="Buscar notas o comandos" />
        <kbd>{{ searchShortcut }}</kbd>
      </label>
      <div class="palette-list" role="listbox">
        <button
          v-for="(item, index) in paletteCommands"
          :key="item.id"
          type="button"
          role="option"
          :aria-selected="index === paletteIndex"
          :class="{ active: index === paletteIndex }"
          @mouseenter="paletteIndex = index"
          @click="runPaletteItem(index)"
        >
          <strong>{{ item.label }}</strong>
          <span>{{ item.hint }}</span>
        </button>
        <p v-if="!paletteCommands.length" class="workspace-menu-empty">Sin resultados.</p>
      </div>
    </form>
  </div>
  <main class="app-shell" @click="closeContextMenus">
    <aside class="navigation-panel">
      <header class="brand">
        <img class="brand-mark" src="/cerebelo-logo.png" alt="Cerebelo" />
        <div class="brand-name">cerebelo</div>
        <button class="quiet-icon settings-icon" aria-label="Preferencias" title="Preferencias" @click="settingsOpen = true">
          <Settings :size="15" :stroke-width="1.8" />
        </button>
      </header>

      <button
        class="nav-item"
        data-drop-folder=""
        :class="{ current: selectedFolder === null && !graphViewOpen, 'drag-over': dragOverFolder === '' }"
        @click="selectFolder(null)"
      >
        <Files :size="15" :stroke-width="1.8" />
        <span>All Notes</span>
        <span class="nav-count">{{ totalNotes }}</span>
      </button>
      <button class="nav-item" :class="{ current: graphViewOpen }" :disabled="!workspacePath" @click="openGraphView">
        <Network :size="15" :stroke-width="1.8" />
        <span>Connections</span>
      </button>

      <div class="navigation-section">
        <div class="section-title">
          <span>WORKSPACE</span>
          <button class="quiet-icon" aria-label="Espacios recientes" title="Espacios recientes" @click.stop="workspaceMenuOpen = !workspaceMenuOpen">
            <ChevronDown :size="14" />
          </button>
        </div>
        <button class="workspace-item" :title="workspacePath" @click.stop="workspaceMenuOpen = !workspaceMenuOpen">
          <Folder :size="14" :stroke-width="1.8" />
          <span>{{ workspaceName }}</span>
          <ChevronDown class="folder-chevron" :size="13" />
        </button>
        <div v-if="workspaceMenuOpen" class="workspace-menu" @click.stop>
          <button v-for="path in otherWorkspaces" :key="path" :title="path" @click="openRecentWorkspace(path)">
            <Folder :size="13" /> {{ workspaceLabel(path) }}
          </button>
          <p v-if="!otherWorkspaces.length" class="workspace-menu-empty">No hay otros espacios recientes.</p>
          <button @click="chooseWorkspace"><FolderPlus :size="13" /> Elegir carpeta</button>
          <button @click="openNewWorkspaceDialog"><Plus :size="13" /> Nuevo espacio</button>
        </div>
        <div class="section-title folder-section-title">
          <span>FOLDERS</span>
          <button class="quiet-icon" aria-label="Crear carpeta" title="Crear carpeta" :disabled="!workspacePath" @click="openFolderDialog">
            <FolderPlus :size="14" />
          </button>
        </div>
        <div class="folder-list">
          <button
            v-for="folder in folders"
            :key="folder.path"
            class="folder-nav-item"
            :style="{ paddingLeft: `${9 + folder.depth * 12}px` }"
            :title="folder.path"
            :data-drop-folder="folder.path"
            :class="{ 'drag-over': dragOverFolder === folder.path, selected: selectedFolder === folder.path }"
            @click="selectFolder(folder.path)"
            @contextmenu.prevent.stop="openFolderContextMenu($event, folder.path)"
          >
            <Folder :size="13" :stroke-width="1.8" />
            <span>{{ folder.name }}</span>
            <span class="folder-count">{{ folder.count }}</span>
          </button>
        </div>
        <button class="nav-item create-nav" :disabled="!workspacePath" @click="createNote">
          <Plus :size="15" />
          <span>New note</span>
          <kbd>{{ newNoteShortcut }}</kbd>
        </button>
      </div>

      <footer class="navigation-footer">
        <span class="sync-dot" :class="{ syncing: saveState === 'saving', failed: saveState === 'error' }"></span>
        <span>{{ saveState === "error" ? "Couldn't save" : saveState === "saving" ? "Saving changes" : "Markdown files · local" }}</span>
      </footer>
    </aside>

    <aside class="notes-panel">
      <header class="notes-heading">
        <h1>All Notes</h1>
        <button class="quiet-icon new-note-button" aria-label="Crear nota" title="Crear nota" :disabled="!workspacePath" @click="createNote">
          <FilePlus2 :size="16" :stroke-width="1.8" />
        </button>
      </header>
      <label class="search-box">
        <Search class="search-glyph" :size="14" :stroke-width="1.8" aria-hidden="true" />
        <input v-model="searchQuery" placeholder="Buscar en las notas" aria-label="Buscar notas" />
      </label>
      <div v-if="workspacePath && totalNotes" class="note-filters">
        <button
          v-for="[tag, count] in tagCounts"
          :key="tag"
          class="tag-chip"
          :class="{ selected: selectedTags.includes(tag) }"
          @click="toggleTagFilter(tag)"
        >{{ tag }} <span>{{ count }}</span></button>
        <PrioritySelect v-model="selectedPriority" empty-label="Prioridad" />
        <select v-model="noteSort" aria-label="Ordenar notas">
          <option value="recent">Recientes</option>
          <option value="priority">Prioridad</option>
        </select>
      </div>

      <nav class="note-list" aria-label="Notas">
        <button
          v-for="note in visibleNotes"
          :key="note.id"
          class="note-item"
          :class="{ active: selectedNoteId === note.id, dragging: draggingNoteId === note.id }"
          @click="handleNoteClick(note.id)"
          @pointerdown="beginNoteDrag($event, note)"
          @contextmenu.prevent.stop="openNoteContextMenu($event, note)"
        >
          <span class="note-title-line">
            <FileText class="note-status" :size="12" :stroke-width="1.8" aria-hidden="true" />
            <strong>{{ note.title }}</strong>
          </span>
          <span class="note-meta">
            <time>{{ formatDate(note.modifiedAt) }}</time>
            <span>·</span>
            <span>.md</span>
          </span>
          <span class="note-preview">{{ (searchQuery && note.snippet) || note.preview || "Sin contenido" }}</span>
          <span v-if="note.tags.length" class="note-tags">{{ note.tags.join(" · ") }}</span>
        </button>
        <div v-if="!visibleNotes.length && !loading" class="empty-list">
          <Sparkles class="empty-list-icon" :size="22" :stroke-width="1.6" aria-hidden="true" />
          <p>{{ searchQuery ? "No hay notas que coincidan." : "Esta carpeta está vacía." }}</p>
          <button v-if="!searchQuery && workspacePath" class="text-action" @click="createNote">Crear primera nota</button>
          <button v-else-if="!workspacePath" class="text-action" @click="chooseWorkspace">Elegir carpeta</button>
        </div>
      </nav>
      <footer class="notes-footer">{{ visibleNotes.length }} {{ visibleNotes.length === 1 ? "nota" : "notas" }}</footer>
    </aside>

    <div
      v-if="noteContextMenu"
      class="note-context-menu"
      role="menu"
      :style="{ left: `${noteContextMenu.x}px`, top: `${noteContextMenu.y}px` }"
      @click.stop
    >
      <div class="context-menu-title">{{ noteContextMenu.note.title }}</div>
      <button role="menuitem" @click="openContextNote"><FileText :size="14" /> Abrir nota</button>
      <button role="menuitem" @click="startRenameNote(noteContextMenu.note)"><PencilLine :size="14" /> Renombrar nota</button>
      <button role="menuitem" @click="copyContextNoteLink"><Files :size="14" /> Copiar enlace Markdown</button>
      <div class="context-menu-divider"></div>
      <button class="context-delete" role="menuitem" @click="deleteContextNote"><Trash2 :size="14" /> Eliminar nota</button>
    </div>
    <div
      v-if="folderContextMenu"
      class="note-context-menu"
      role="menu"
      :style="{ left: `${folderContextMenu.x}px`, top: `${folderContextMenu.y}px` }"
      @click.stop
    >
      <div class="context-menu-title">{{ folderContextMenu.path }}</div>
      <button role="menuitem" @click="openContextFolder"><Folder :size="14" /> Abrir carpeta</button>
      <button role="menuitem" @click="createSubfolderFromContext"><FolderPlus :size="14" /> Nueva subcarpeta</button>
      <button role="menuitem" @click="startRenameFolder(folderContextMenu.path)"><PencilLine :size="14" /> Renombrar carpeta</button>
      <button role="menuitem" @click="beginMoveFolder(folderContextMenu.path)"><ArrowRight :size="14" /> Mover carpeta</button>
      <div class="context-menu-divider"></div>
      <button class="context-delete" role="menuitem" @click="deleteContextFolder"><Trash2 :size="14" /> Eliminar carpeta</button>
    </div>

    <section v-if="graphViewOpen" class="editor-panel graph-panel">
      <header class="document-header">
        <div class="document-heading">
          <div class="breadcrumbs"><strong>Conexiones</strong></div>
          <div class="document-subtitle">
            <span>{{ graphNotes.length }} notas</span>
            <span class="sub-separator">·</span>
            <span>{{ graphEdgeCount }} relaciones</span>
          </div>
        </div>
        <div class="document-actions">
          <button class="quiet-icon" title="Actualizar conexiones" aria-label="Actualizar conexiones" @click="reloadGraph">
            <Network :size="15" />
          </button>
          <button class="quiet-icon" title="Cerrar vista de conexiones" aria-label="Cerrar vista de conexiones" @click="graphViewOpen = false">
            <X :size="16" />
          </button>
        </div>
      </header>
      <div class="synapse-filters" aria-label="Filtrar relaciones">
        <button type="button" :class="{ selected: synapseFilter === '' }" @click="synapseFilter = ''">Todas</button>
        <button
          v-for="type in relationTypes"
          :key="type.id"
          type="button"
          :class="['relation-' + type.id, { selected: synapseFilter === type.id }]"
          @click="synapseFilter = synapseFilter === type.id ? '' : type.id"
        >{{ type.label }}</button>
      </div>
      <div v-if="errorMessage" class="error-banner" role="alert">{{ errorMessage }}</div>
      <div v-if="graphLoading" class="graph-message">Leyendo enlaces de tus notas…</div>
      <div v-else-if="graphError" class="graph-message">
        <p>{{ graphError }}</p>
        <button class="text-action" @click="reloadGraph">Reintentar</button>
      </div>
      <div v-else-if="!graphNotes.length" class="graph-message">Aún no hay notas para conectar.</div>
      <NeuronGraph
        v-else
        :notes="graphNotes"
        :synapses="visibleSynapses"
        :active-id="selectedNoteId"
        :theme="effectiveTheme"
        :accent="accent"
        @open="openGraphNoteById"
      />
    </section>

    <section v-else class="editor-panel">
      <template v-if="workspacePath && selectedNote">
        <header class="document-header">
          <div class="document-heading">
            <div class="breadcrumbs">
              <span>All Notes</span>
              <span class="crumb-separator">/</span>
              <strong>{{ selectedNote.title }}</strong>
            </div>
            <div class="document-subtitle">
              <span class="document-icon" aria-hidden="true">▤</span>
              <span>{{ workspaceName }}</span>
              <span class="sub-separator">·</span>
              <span>{{ saveLabel }}</span>
            </div>
          </div>
          <div class="document-actions">
            <button
              class="quiet-icon"
              :class="{ 'agent-open': agentOpen }"
              title="Agente"
              aria-label="Agente"
              :aria-pressed="agentOpen"
              @click="agentOpen = !agentOpen"
            ><Bot :size="15" /></button>
            <div class="history-switch" aria-label="Historial">
              <button title="Nota anterior" aria-label="Nota anterior" :disabled="historyIndex <= 0" @click="travelHistory(-1)"><ChevronLeft :size="15" /></button>
              <button title="Nota siguiente" aria-label="Nota siguiente" :disabled="historyIndex < 0 || historyIndex >= noteHistory.length - 1" @click="travelHistory(1)"><ChevronRight :size="15" /></button>
            </div>
            <div class="view-switch" aria-label="Vista del editor">
              <button :class="{ selected: editorMode === 'edit' }" title="Editor" aria-label="Solo editor" @click="editorMode = 'edit'"><Pencil :size="14" /></button>
              <button :class="{ selected: editorMode === 'split' }" title="Editor y vista previa" aria-label="Vista dividida" @click="editorMode = 'split'"><Columns2 :size="15" /></button>
              <button :class="{ selected: editorMode === 'preview' }" title="Vista previa" aria-label="Solo vista previa" @click="editorMode = 'preview'"><Eye :size="15" /></button>
            </div>
            <button
              class="quiet-icon delete-note-button"
              title="Más opciones"
              aria-label="Más opciones"
              :aria-expanded="actionsMenuOpen"
              @click="actionsMenuOpen = !actionsMenuOpen"
            ><MoreVertical :size="16" /></button>
            <div v-if="actionsMenuOpen" class="note-action-menu">
              <button @click="deleteFromMenu"><Trash2 :size="13" /> Eliminar nota</button>
            </div>
          </div>
        </header>
        <div class="note-meta-line">
          <button v-for="tag in selectedNote.tags" :key="tag" type="button" class="tag-chip selected" :disabled="metadataBusy" @click="removeTag(tag)">{{ tag }} <span>×</span></button>
          <input
            v-if="tagFieldOpen"
            ref="tagInput"
            v-model="tagDraft"
            class="metadata-input"
            placeholder="Etiqueta"
            aria-label="Añadir etiqueta"
            :disabled="metadataBusy"
            @keydown.enter.prevent="commitTag"
            @keydown.escape.prevent="tagFieldOpen = false"
            @blur="commitTag"
          />
          <button v-else type="button" class="meta-quiet" @click="openTagField">+ etiqueta</button>
          <PrioritySelect
            :model-value="selectedNote.priority ?? ''"
            empty-label="Prioridad"
            :disabled="metadataBusy"
            :extra="selectedNote.priority && !knownPriorities.includes(selectedNote.priority) ? selectedNote.priority : null"
            @update:model-value="setNotePriority"
          />
          <input
            v-if="statusFieldOpen"
            ref="statusInput"
            class="metadata-input status-input"
            :value="statusDraft"
            placeholder="Estado"
            aria-label="Estado"
            :disabled="metadataBusy"
            @change="onStatusChange"
            @blur="statusFieldOpen = false"
            @keydown.escape.prevent="statusFieldOpen = false"
          />
          <button v-else type="button" class="meta-quiet" @click="openStatusField">{{ statusDraft || "+ estado" }}</button>
          <button
            v-for="link in noteSynapses"
            :key="link.id"
            type="button"
            class="link-chip"
            :title="`${link.direction} · ${relationLabel(link.relationType)} · ${originLabel(link.origin)}`"
            @click="selectNote(link.otherId)"
          >
            <span class="relation-mark" :class="'relation-' + link.relationType" aria-hidden="true"></span>
            {{ link.title }}
            <span v-if="link.origin === 'manual'" @click.stop="removeManualSynapse(link.id)">×</span>
          </button>
          <template v-if="linkComposerOpen">
            <select v-model="newRelationType" class="meta-select" aria-label="Tipo de relación">
              <option v-for="type in relationTypes" :key="type.id" :value="type.id">{{ type.label }}</option>
            </select>
            <select v-model="newRelationTarget" class="meta-select" aria-label="Nota relacionada" @change="addManualSynapse">
              <option value="">Nota</option>
              <option v-for="note in linkTargets" :key="note.id" :value="note.id">{{ note.title }}</option>
            </select>
          </template>
          <button v-else type="button" class="meta-quiet" @click="linkComposerOpen = true">+ relación</button>
        </div>
        <p v-if="unresolvedLinks.length" class="synapse-broken">Sin nota: {{ unresolvedLinks.join(", ") }}</p>

        <div v-if="errorMessage" class="error-banner" role="alert">{{ errorMessage }}</div>
        <div class="editor-row">
        <div class="editor-surface" @click="handleEditorLinkClick">
          <MdEditor
            v-if="editorMode !== 'preview'"
            v-model="activeContent"
            class="markdown-editor"
            language="en-US"
            :theme="effectiveTheme"
            preview-theme="github"
            code-theme="github"
            :on-change="handleEditorChange"
            :on-upload-img="handleImageUpload"
            :preview="editorMode === 'split'"
            :scroll-auto="editorMode === 'split'"
            :input-box-width="editorMode === 'split' ? '50%' : '100%'"
            :toolbars="[
              'bold', 'italic', 'strikeThrough', '-',
              'title', 'quote', 'unorderedList', 'orderedList', 'task', '-',
              'codeRow', 'code', 'link', 'image', 'table', 'mermaid', 'katex', '-',
              'revoke', 'next', '=',
              'prettier', 'catalog',
            ]"
            :footers="['markdownTotal', '=', 'scrollSwitch']"
            :no-mermaid="false"
            :no-katex="false"
            :no-echarts="false"
          />
          <MdPreview
            v-else
            class="markdown-preview"
            :model-value="activeContent"
            language="en-US"
            :theme="effectiveTheme"
            preview-theme="github"
            code-theme="github"
            :no-mermaid="false"
            :no-katex="false"
            :no-echarts="false"
          />
        </div>
        <AgentPanel
          v-if="agentOpen"
          :note-id="selectedNoteId"
          :note-title="selectedNote.title"
          :note-markdown="activeContent"
          :theme="effectiveTheme"
          :revision="aiRevision"
          @close="agentOpen = false"
          @replace-note="applyAgentEdit"
        />
        </div>
      </template>
      <div v-else-if="!workspacePath" class="welcome-state">
        <img class="welcome-mark logo-welcome" src="/cerebelo-logo.png" alt="Cerebelo" />
        <p class="welcome-eyebrow">YOUR THINKING SPACE</p>
        <h2>All your notes,<br />in one calm place.</h2>
        <p>Choose a folder to open your Markdown notes. Cerebelo keeps them as regular files on your device.</p>
        <button class="primary-button" @click="chooseWorkspace">Choose notes folder <ArrowRight :size="14" /></button>
        <button class="text-action welcome-create" @click="openNewWorkspaceDialog">Crear un espacio nuevo</button>
      </div>
      <div v-else-if="errorMessage" class="welcome-state error-state">
        <div class="welcome-mark error-mark" aria-hidden="true">!</div>
        <h2>Couldn’t open this folder</h2>
        <p>{{ errorMessage }}</p>
        <button class="primary-button" @click="chooseWorkspace">Choose another folder</button>
      </div>
      <div v-else-if="loading" class="welcome-state"><p>Loading notes…</p></div>
      <div v-else class="welcome-state">
        <div class="welcome-mark" aria-hidden="true">✳</div>
        <p class="welcome-eyebrow">{{ workspaceName }}</p>
        <h2>Your space is ready.</h2>
        <p>Create a note to start collecting ideas.</p>
        <button class="primary-button" @click="createNote">Create a note <ArrowRight :size="14" /></button>
      </div>
    </section>

    <div v-if="settingsOpen" class="modal-backdrop" @click.self="settingsOpen = false">
      <section class="settings-modal" role="dialog" aria-modal="true" aria-labelledby="settings-title">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">CEREBELO</p>
            <h2 id="settings-title">Preferencias</h2>
          </div>
          <button class="quiet-icon close-settings" aria-label="Cerrar preferencias" @click="settingsOpen = false"><X :size="17" /></button>
        </header>

        <div class="settings-section">
          <h3>Apariencia</h3>
          <p>Elige cómo se ve Cerebelo.</p>
          <div class="appearance-options">
            <button :class="{ chosen: appearance === 'light' }" :aria-pressed="appearance === 'light'" @click="appearance = 'light'">
              <Sun :size="14" /> Claro
            </button>
            <button :class="{ chosen: appearance === 'dark' }" :aria-pressed="appearance === 'dark'" @click="appearance = 'dark'">
              <Moon :size="14" /> Oscuro
            </button>
            <button :class="{ chosen: appearance === 'system' }" :aria-pressed="appearance === 'system'" @click="appearance = 'system'">
              <Monitor :size="14" /> Sistema
            </button>
          </div>
        </div>

        <div class="settings-section">
          <h3>Tipografía del editor</h3>
          <label class="setting-label" for="editor-font">Fuente</label>
          <select id="editor-font" v-model="editorFont" class="settings-select">
            <option value="mackinac">P22 Mackinac</option>
            <option value="system">Sistema</option>
            <option value="sans">Sans serif</option>
            <option value="serif">Serif</option>
            <option value="mono">Monoespaciada</option>
          </select>
          <label class="size-label" for="editor-font-size">
            <span>Tamaño</span><strong>{{ editorFontSize }} px</strong>
          </label>
          <input
            id="editor-font-size"
            v-model.number="editorFontSize"
            class="size-slider"
            type="range"
            min="12"
            max="24"
            step="1"
          />
        </div>

        <div class="settings-section">
          <h3>Agente</h3>
          <p>DeepSeek u OpenAI. La clave se guarda en este equipo, fuera de tus notas.</p>
          <label class="setting-label" for="ai-provider">Proveedor</label>
          <select id="ai-provider" class="settings-select" :value="aiProvider" @change="onAiProviderInput">
            <option value="deepseek">DeepSeek</option>
            <option value="openai">OpenAI</option>
          </select>
          <label class="setting-label" for="ai-model">Modelo</label>
          <input id="ai-model" v-model="aiModel" class="settings-select" list="ai-models" spellcheck="false" autocomplete="off" />
          <datalist id="ai-models">
            <option value="deepseek-flash" />
            <option value="deepseek-v4-pro" />
            <option value="gpt-5.4" />
          </datalist>
          <label class="setting-label" for="ai-key">API key</label>
          <input
            id="ai-key"
            v-model="aiKeyDraft"
            class="settings-select"
            type="password"
            spellcheck="false"
            autocomplete="off"
            :placeholder="aiHasKey ? 'Ya hay una clave guardada' : 'Pega tu API key'"
          />
          <p class="ai-key-status">{{ aiHasKey ? `Guardada ····${aiKeyHint}` : "Todavía no hay clave." }}</p>
          <p v-if="aiSettingsError" class="folder-error" role="alert">{{ aiSettingsError }}</p>
          <div class="ai-key-actions">
            <button type="button" class="reset-button" :disabled="aiSaving || !aiHasKey" @click="removeAiKey">Quitar clave</button>
            <button type="button" class="done-button" :disabled="aiSaving" @click="persistAiSettings">{{ aiSaving ? "Guardando…" : "Guardar" }}</button>
          </div>
        </div>

        <div class="settings-section accent-section">
          <h3>Color de acento</h3>
          <p>Pequeños detalles, sin distraer de tus notas.</p>
          <div class="accent-options" role="group" aria-label="Color de acento">
            <button
              v-for="option in accentOptions"
              :key="option.value"
              class="accent-swatch"
              :class="{ chosen: accent === option.value }"
              :aria-label="option.label"
              :aria-pressed="accent === option.value"
              :title="option.label"
              @click="accent = option.value"
            >
              <span :style="{ backgroundColor: option.light }"></span>
            </button>
          </div>
        </div>

        <footer class="settings-footer">
          <button class="reset-button" @click="resetPreferences">Restaurar valores iniciales</button>
          <button class="done-button" @click="settingsOpen = false">Listo</button>
        </footer>
      </section>
    </div>

    <div v-if="folderDialogOpen" class="modal-backdrop" @click.self="folderDialogOpen = false">
      <form class="settings-modal folder-modal" @submit.prevent="createFolder">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">ORGANIZA TUS NOTAS</p>
            <h2>Nueva carpeta</h2>
          </div>
          <button type="button" class="quiet-icon close-settings" aria-label="Cerrar" @click="folderDialogOpen = false">
            <X :size="17" />
          </button>
        </header>
        <label class="setting-label" for="folder-name">Nombre</label>
        <input id="folder-name" v-model="folderName" class="settings-select" autofocus placeholder="Por ejemplo, Proyectos" />
        <p v-if="selectedFolder" class="folder-parent-hint">Se creará dentro de “{{ selectedFolder }}”.</p>
        <div v-if="errorMessage" class="folder-error" role="alert">{{ errorMessage }}</div>
        <footer class="settings-footer">
          <button type="button" class="reset-button" @click="folderDialogOpen = false">Cancelar</button>
          <button type="submit" class="done-button" :disabled="!folderName.trim()">Crear carpeta</button>
        </footer>
      </form>
    </div>

    <div v-if="renameTarget" class="modal-backdrop" @click.self="closeRenameDialog">
      <form class="settings-modal folder-modal" @submit.prevent="submitRename">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">ORGANIZA TUS NOTAS</p>
            <h2>{{ renameTarget.kind === "note" ? "Renombrar nota" : "Renombrar carpeta" }}</h2>
          </div>
          <button type="button" class="quiet-icon close-settings" aria-label="Cancelar" :disabled="renameBusy" @click="closeRenameDialog">
            <X :size="17" />
          </button>
        </header>
        <label class="setting-label" for="rename-name">Nombre</label>
        <input id="rename-name" v-model="renameValue" class="settings-select" autofocus required />
        <div v-if="renameError" class="folder-error" role="alert">{{ renameError }}</div>
        <footer class="settings-footer">
          <button type="button" class="reset-button" :disabled="renameBusy" @click="closeRenameDialog">Cancelar</button>
          <button type="submit" class="done-button" :disabled="!renameValue.trim() || renameBusy">
            {{ renameBusy ? "Guardando…" : "Guardar nombre" }}
          </button>
        </footer>
      </form>
    </div>

    <div v-if="pendingDeleteFolder" class="modal-backdrop" @click.self="cancelFolderDeletion">
      <section class="settings-modal folder-delete-modal" role="dialog" aria-modal="true" aria-labelledby="delete-folder-title">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">CONFIRMAR ELIMINACIÓN</p>
            <h2 id="delete-folder-title">¿Eliminar esta carpeta?</h2>
          </div>
          <button class="quiet-icon close-settings" aria-label="Cancelar" :disabled="folderDeleteBusy" @click="cancelFolderDeletion">
            <X :size="17" />
          </button>
        </header>
        <p class="folder-delete-path">{{ pendingDeleteFolder }}</p>
        <p class="folder-delete-warning">Se eliminarán la carpeta, sus subcarpetas y todos los archivos que contiene. Esta acción no se puede deshacer.</p>
        <div v-if="errorMessage" class="folder-error" role="alert">{{ errorMessage }}</div>
        <footer class="settings-footer">
          <button class="reset-button" :disabled="folderDeleteBusy" @click="cancelFolderDeletion">Cancelar</button>
          <button class="delete-confirm-button" :disabled="folderDeleteBusy" @click="confirmFolderDeletion">
            <Trash2 :size="13" /> {{ folderDeleteBusy ? "Eliminando…" : "Eliminar carpeta" }}
          </button>
        </footer>
      </section>
    </div>
    <div v-if="newWorkspaceOpen" class="modal-backdrop" @click.self="newWorkspaceOpen = false">
      <form class="settings-modal folder-modal" @submit.prevent="submitNewWorkspace">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">ESPACIO NUEVO</p>
            <h2>Crear una carpeta vacía</h2>
          </div>
          <button type="button" class="quiet-icon close-settings" aria-label="Cerrar" :disabled="newWorkspaceBusy" @click="newWorkspaceOpen = false">
            <X :size="17" />
          </button>
        </header>
        <label class="setting-label" for="workspace-name">Nombre</label>
        <input id="workspace-name" v-model="newWorkspaceName" class="settings-select" autofocus placeholder="Por ejemplo, Diario" />
        <p class="folder-parent-hint">Después eliges la carpeta donde se creará. No se añaden subcarpetas.</p>
        <footer class="settings-footer">
          <button type="button" class="reset-button" :disabled="newWorkspaceBusy" @click="newWorkspaceOpen = false">Cancelar</button>
          <button type="submit" class="done-button" :disabled="!newWorkspaceName.trim() || newWorkspaceBusy">
            {{ newWorkspaceBusy ? "Creando…" : "Elegir ubicación" }}
          </button>
        </footer>
      </form>
    </div>

    <div v-if="moveFolderFrom" class="modal-backdrop" @click.self="moveFolderFrom = null">
      <form class="settings-modal folder-modal" @submit.prevent="submitMoveFolder">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">MOVER CARPETA</p>
            <h2>{{ moveFolderFrom }}</h2>
          </div>
          <button type="button" class="quiet-icon close-settings" aria-label="Cerrar" :disabled="moveFolderBusy" @click="moveFolderFrom = null">
            <X :size="17" />
          </button>
        </header>
        <label class="setting-label" for="move-folder-destination">Destino</label>
        <select id="move-folder-destination" v-model="moveFolderDestination" class="settings-select">
          <option value="">Raíz del espacio</option>
          <option v-for="path in moveFolderChoices" :key="path" :value="path">{{ path }}</option>
        </select>
        <footer class="settings-footer">
          <button type="button" class="reset-button" :disabled="moveFolderBusy" @click="moveFolderFrom = null">Cancelar</button>
          <button type="submit" class="done-button" :disabled="moveFolderBusy">{{ moveFolderBusy ? "Moviendo…" : "Mover" }}</button>
        </footer>
      </form>
    </div>

    <div v-if="conflictChoice" class="modal-backdrop">
      <section class="settings-modal folder-modal" role="dialog" aria-modal="true" aria-labelledby="conflict-title">
        <header class="settings-header">
          <div>
            <p class="settings-eyebrow">CAMBIO EXTERNO</p>
            <h2 id="conflict-title">{{ conflictChoice.missing ? "El archivo ya no está" : "Esta nota cambió fuera de Cerebelo" }}</h2>
          </div>
        </header>
        <p class="folder-delete-warning">
          {{ conflictChoice.missing
            ? "Hay cambios locales sin guardar. Puedes volver a crear el archivo con ellos o descartarlos."
            : "Hay ediciones aquí que todavía no se guardaron. Recargar las descarta. Conservar las guarda encima del archivo." }}
        </p>
        <footer class="settings-footer">
          <button type="button" class="reset-button" @click="reloadFromDisk">{{ conflictChoice.missing ? "Descartar" : "Recargar" }}</button>
          <button type="button" class="done-button" @click="keepLocalEdits">Conservar mis cambios</button>
        </footer>
      </section>
    </div>

    <div
      v-if="dragGhost"
      class="drag-ghost"
      :style="{ left: `${dragGhost.x}px`, top: `${dragGhost.y}px` }"
    >
      {{ dragGhost.title }}
    </div>
  </main>
</template>

<style>
@font-face {
  font-family: "P22 Mackinac Pro";
  src: url("./assets/fonts/p22-mackinac-pro-medium.woff2") format("woff2");
  font-weight: 500;
  font-style: normal;
  font-display: swap;
}

:root {
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  color: var(--text);
  background: var(--app-bg);
  font-synthesis: none;
  text-rendering: optimizeLegibility;
  -webkit-font-smoothing: antialiased;
  color-scheme: light;
  --app-bg: #f5f5f5;
  --sidebar-bg: #efefef;
  --panel-bg: #fafafa;
  --editor-bg: #fff;
  --text: #202020;
  --muted: #808080;
  --line: #e5e5e5;
  --hover-bg: #ebebeb;
  --selected-bg: #e1e1e1;
  --brand-blue: #252b67;
  --brand-red: #e02027;
  --accent: var(--brand-blue);
  --accent-soft: #e8e9f2;
  --ink: var(--text);
  --blue: var(--accent);
  --blue-pale: var(--accent-soft);
  --danger: var(--brand-red);
  --note-font-family: "P22 Mackinac Pro", "Iowan Old Style", Palatino, Georgia, serif;
  --note-font-size: 14px;
}

:root[data-theme="dark"] {
  color-scheme: dark;
  --app-bg: #171717;
  --sidebar-bg: #1d1d1d;
  --panel-bg: #222;
  --editor-bg: #191919;
  --text: #e8e8e6;
  --muted: #a1a19b;
  --line: #363636;
  --hover-bg: #2b2b2b;
  --selected-bg: #333;
  --danger: #ff7278;
}

* { box-sizing: border-box; }
body { margin: 0; min-width: 1024px; min-height: 100vh; }
button, input { font: inherit; }
button { color: inherit; }
.app-shell { display: grid; width: 100%; height: 100vh; min-height: 640px; grid-template-columns: 228px 300px minmax(0, 1fr); overflow: hidden; background: var(--app-bg); }

.navigation-panel { display: flex; min-width: 0; flex-direction: column; padding: 11px 9px 10px; border-right: 1px solid var(--line); background: var(--sidebar-bg); }
.brand { display: flex; height: 42px; align-items: center; gap: 9px; padding: 0 7px; margin-bottom: 12px; }
.brand-mark { display: block; width: 27px; height: 27px; flex: 0 0 27px; object-fit: contain; }
.brand-name { flex: 1; font-size: 16px; font-weight: 650; letter-spacing: -.5px; }
.quiet-icon { display: grid; width: 29px; height: 29px; flex: 0 0 29px; place-items: center; border: 0; border-radius: 6px; background: transparent; color: var(--muted); font-size: 15px; cursor: pointer; }
.quiet-icon:hover { background: var(--hover-bg); color: var(--ink); }
.quiet-icon:disabled { opacity: .4; cursor: default; }
.settings-icon { font-size: 16px; }
.nav-item, .workspace-item { display: flex; width: 100%; min-width: 0; height: 36px; align-items: center; gap: 9px; padding: 0 9px; border: 0; border-radius: 5px; background: transparent; color: var(--text); text-align: left; font-size: 15px; cursor: pointer; }
.nav-item > svg, .workspace-item > svg, .folder-nav-item > svg { flex: 0 0 auto; color: var(--muted); }
.nav-item.current { background: var(--accent-soft); color: var(--text); }
.nav-item.drag-over, .folder-nav-item.drag-over { outline: 1px dashed var(--accent); background: var(--accent-soft); }
.nav-item:disabled { opacity: .45; cursor: default; }
.nav-item.current > svg { color: var(--accent); }
.nav-glyph { width: 16px; color: var(--muted); font-size: 14px; text-align: center; }
.nav-count { margin-left: auto; color: var(--muted); font-size: 13px; }
.navigation-section { margin-top: 21px; }
.section-title { display: flex; height: 28px; align-items: center; justify-content: space-between; padding-left: 9px; color: var(--muted); font-size: 13px; font-weight: 650; letter-spacing: .45px; }
.section-title .quiet-icon { width: 24px; height: 24px; }
.workspace-item { margin-bottom: 4px; }
.workspace-item:hover, .nav-item:not(.current):hover { background: var(--hover-bg); }
.workspace-item > span:nth-child(2) { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.workspace-menu { display: flex; flex-direction: column; gap: 2px; margin: 0 0 8px; padding: 4px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-bg); }
.workspace-menu button { display: flex; width: 100%; min-width: 0; height: 32px; align-items: center; gap: 8px; padding: 0 8px; border: 0; border-radius: 5px; background: transparent; color: var(--text); text-align: left; font-size: 13px; cursor: pointer; }
.workspace-menu button:hover { background: var(--hover-bg); }
.workspace-menu button span, .workspace-menu button { overflow: hidden; }
.workspace-menu-empty { margin: 4px 8px; color: var(--muted); font-size: 12px; }
.folder-glyph { color: var(--muted); font-size: 13px; }
.folder-chevron { color: var(--muted); }
.folder-section-title { margin-top: 13px; }
.folder-list { max-height: 34vh; overflow: auto; }
.folder-nav-item { display: flex; width: 100%; min-width: 0; height: 34px; align-items: center; gap: 8px; padding: 0 8px; border: 0; border-radius: 5px; background: transparent; color: var(--text); text-align: left; font-size: 14px; cursor: pointer; }
.folder-nav-item:hover { background: var(--hover-bg); }
.folder-nav-item.selected { background: var(--selected-bg); }
.folder-nav-item.selected > svg { color: var(--accent); }
.folder-nav-item > span:nth-child(2) { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.folder-count { color: var(--muted); font-size: 12px; }
.create-nav { color: var(--text); }
.create-nav:disabled { opacity: .45; cursor: default; }
.create-glyph { font-size: 16px; }
.create-nav kbd { margin-left: auto; color: var(--muted); font-size: 12px; }
.navigation-footer { display: flex; align-items: center; gap: 7px; padding: 10px 8px 0; margin-top: auto; border-top: 1px solid var(--line); color: var(--muted); font-size: 12px; }
.sync-dot { width: 6px; height: 6px; border-radius: 50%; background: #777; }
.sync-dot.syncing { background: var(--accent); }
.sync-dot.failed { background: var(--danger); }

.notes-panel { display: flex; min-width: 0; flex-direction: column; border-right: 1px solid var(--line); background: var(--panel-bg); }
.notes-heading { display: flex; height: 50px; flex: 0 0 50px; align-items: center; justify-content: space-between; padding: 0 14px; }
.notes-heading h1 { margin: 0; font-size: 18px; font-weight: 650; letter-spacing: -.2px; }
.new-note-button { font-size: 18px; }
.search-box { display: flex; height: 36px; flex: 0 0 36px; align-items: center; gap: 7px; padding: 0 8px; margin: 0 10px 9px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); color: var(--muted); }
.search-glyph { font-size: 17px; line-height: 1; }
.search-box > svg { flex: 0 0 auto; color: var(--muted); }
.search-box input { width: 100%; min-width: 0; border: 0; outline: 0; color: var(--ink); background: transparent; font-size: 14px; }
.search-box input::placeholder { color: var(--muted); }
.search-box kbd { flex-shrink: 0; color: var(--muted); font-size: 11px; }
.note-filters { display: flex; flex-wrap: wrap; gap: 6px; padding: 0 10px 8px; }
.note-filters select, .metadata-input { height: 28px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); color: var(--text); font-size: 12px; }
.note-filters select { max-width: 112px; padding: 0 6px; }
.tag-chip { display: inline-flex; align-items: center; gap: 4px; height: 24px; padding: 0 8px; border: 1px solid var(--line); border-radius: 999px; background: transparent; color: var(--text); font-size: 12px; cursor: pointer; }
.tag-chip.selected { border-color: var(--accent); background: var(--accent-soft); }
.tag-chip span { color: var(--muted); }
.note-tags { overflow: hidden; padding-left: 15px; color: var(--muted); font-size: 11px; text-overflow: ellipsis; white-space: nowrap; }
.note-meta-line { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; min-height: 40px; padding: 6px 22px; border-bottom: 1px solid var(--line); }
.metadata-input { width: 108px; padding: 0 8px; }
.status-input { width: 108px; }
.meta-quiet { height: 26px; padding: 0 2px; border: 0; background: transparent; color: var(--muted); font-size: 12px; cursor: pointer; }
.meta-quiet:hover { color: var(--text); }
.meta-select { height: 26px; max-width: 140px; padding: 0 6px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); color: var(--text); font-size: 12px; }
.link-chip { display: inline-flex; align-items: center; gap: 5px; height: 26px; padding: 0 8px; border: 0; border-radius: 999px; background: transparent; color: var(--text); font-size: 12px; cursor: pointer; }
.link-chip:hover { background: var(--hover-bg); }
.link-chip span:last-child { color: var(--muted); }
.synapse-broken { margin: 0; padding: 0 22px 8px; color: var(--muted); font-size: 12px; }
.synapse-filters { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
.synapse-filters { padding: 8px 22px; border-bottom: 1px solid var(--line); }
.synapse-filters button, .relation-choice { height: 26px; padding: 0 8px; border: 1px solid var(--line); border-radius: 999px; background: transparent; color: var(--muted); font-size: 12px; cursor: pointer; }
.synapse-filters button.selected, .relation-choice.selected { color: var(--text); background: color-mix(in srgb, var(--relation) 16%, var(--editor-bg)); border-color: color-mix(in srgb, var(--relation) 45%, var(--line)); }
.relation-mark { width: 8px; height: 8px; flex: 0 0 8px; border-radius: 50%; background: var(--relation, var(--accent)); }
.relation-connection { --relation: var(--accent); }
.relation-semantic { --relation: #3b6fe0; }
.relation-dependency { --relation: #d4880c; }
.relation-inspiration { --relation: #7a5af8; }
.relation-contradiction { --relation: #e02027; }
.relation-hierarchy { --relation: #0f8a6a; }
:root[data-theme="dark"] .relation-semantic { --relation: #8eb0ff; }
:root[data-theme="dark"] .relation-dependency { --relation: #f0b429; }
:root[data-theme="dark"] .relation-inspiration { --relation: #b79bff; }
:root[data-theme="dark"] .relation-contradiction { --relation: #ff7278; }
:root[data-theme="dark"] .relation-hierarchy { --relation: #3dbe9a; }
.history-switch { display: flex; }
.history-switch button { display: grid; width: 28px; height: 28px; place-items: center; border: 0; background: transparent; color: var(--muted); cursor: pointer; }
.history-switch button:disabled { opacity: .35; cursor: default; }
.palette-backdrop { position: fixed; z-index: 40; inset: 0; display: flex; justify-content: center; padding-top: 12vh; background: #0004; }
.command-palette { width: min(560px, calc(100vw - 32px)); height: fit-content; padding: 10px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel-bg); box-shadow: 0 18px 50px #0004; }
.palette-search { margin: 0 0 8px; }
.palette-list { display: flex; max-height: 320px; flex-direction: column; gap: 2px; overflow: auto; }
.palette-list button { display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 36px; padding: 6px 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); text-align: left; cursor: pointer; }
.palette-list button.active { background: var(--accent-soft); }
.palette-list strong { overflow: hidden; font-size: 14px; font-weight: 600; text-overflow: ellipsis; white-space: nowrap; }
.palette-list span { flex: 0 0 auto; max-width: 46%; overflow: hidden; color: var(--muted); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
.note-list { flex: 1; overflow: auto; padding: 0 5px; }
.note-item { display: flex; width: 100%; flex-direction: column; gap: 5px; padding: 9px 9px 10px; margin-bottom: 2px; border: 0; border-radius: 5px; background: transparent; text-align: left; cursor: grab; user-select: none; }
.note-item.dragging { opacity: .45; }
.note-item:active { cursor: grabbing; }
.note-item:hover { background: var(--hover-bg); }
.note-item.active { background: var(--selected-bg); }
.note-title-line { display: flex; align-items: flex-start; gap: 6px; }
.note-status { flex: 0 0 auto; margin-top: 2px; color: var(--accent); }
.note-title-line strong { display: -webkit-box; overflow: hidden; font-size: 15px; font-weight: 650; line-height: 1.4; -webkit-box-orient: vertical; -webkit-line-clamp: 2; }
.note-meta { display: flex; align-items: center; gap: 5px; padding-left: 15px; color: var(--blue); font-size: 12px; }
.note-preview { display: -webkit-box; overflow: hidden; padding-left: 15px; color: var(--muted); font-size: 13px; line-height: 1.4; -webkit-box-orient: vertical; -webkit-line-clamp: 2; }
.empty-list { display: flex; flex-direction: column; align-items: center; padding: 50px 18px 0; color: var(--muted); text-align: center; }
.empty-list-icon { color: var(--accent); font-size: 24px; }
.empty-list p { margin: 8px 0; font-size: 14px; }
.text-action { padding: 4px; border: 0; background: transparent; color: var(--blue); font-size: 13px; cursor: pointer; }
.notes-footer { padding: 8px 14px; border-top: 1px solid var(--line); color: var(--muted); font-size: 12px; }

.editor-panel { display: flex; min-width: 0; min-height: 0; flex-direction: column; overflow: hidden; background: var(--editor-bg); }
.editor-row { display: flex; flex: 1; min-width: 0; min-height: 0; }
.quiet-icon.agent-open { color: var(--accent); }
.graph-message { display: flex; flex: 1; flex-direction: column; align-items: center; justify-content: center; color: var(--muted); font-size: 14px; }
.graph-message p { max-width: 70%; text-align: center; }
.document-header { display: flex; min-height: 68px; flex: 0 0 68px; align-items: center; justify-content: space-between; gap: 14px; padding: 0 22px; border-bottom: 1px solid var(--line); }
.document-heading { min-width: 0; }
.breadcrumbs { display: flex; align-items: center; gap: 8px; overflow: hidden; color: var(--muted); font-size: 13px; }
.breadcrumbs > span:first-child { flex: 0 0 auto; }
.crumb-separator { color: var(--muted); }
.breadcrumbs strong { overflow: hidden; color: var(--text); font-size: 18px; font-weight: 650; text-overflow: ellipsis; white-space: nowrap; }
.document-subtitle { display: flex; align-items: center; gap: 6px; margin-top: 6px; color: var(--muted); font-size: 12px; }
.document-icon { color: var(--muted); font-size: 12px; }
.sub-separator { color: var(--muted); }
.document-actions { position: relative; display: flex; flex: 0 0 auto; align-items: center; gap: 8px; }
.view-switch { display: flex; height: 31px; align-items: center; padding: 2px; border: 1px solid var(--line); border-radius: 7px; background: var(--panel-bg); }
.view-switch button { display: grid; width: 31px; height: 25px; place-items: center; border: 0; border-radius: 4px; background: transparent; color: var(--muted); font-size: 15px; cursor: pointer; }
.view-switch button.selected { background: var(--editor-bg); color: var(--text); box-shadow: 0 1px 3px #2222; }
.delete-note-button { font-size: 19px; }
.note-action-menu { position: absolute; z-index: 3; top: 37px; right: 0; width: 135px; padding: 4px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); box-shadow: 0 7px 20px #20201818; }
.note-action-menu button { display: flex; width: 100%; align-items: center; gap: 7px; padding: 7px 8px; border: 0; border-radius: 4px; background: transparent; color: var(--danger); text-align: left; font-size: 13px; cursor: pointer; }
.note-action-menu button:hover { background: var(--hover-bg); }
.note-context-menu { position: fixed; z-index: 30; width: 220px; overflow: hidden; padding: 4px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel-bg); box-shadow: 0 10px 28px #0003; }
.context-menu-title { overflow: hidden; padding: 7px 8px; color: var(--muted); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
.note-context-menu button { display: flex; width: 100%; height: 34px; align-items: center; gap: 8px; padding: 0 8px; border: 0; border-radius: 5px; background: transparent; color: var(--text); text-align: left; font-size: 13px; cursor: pointer; }
.note-context-menu button:hover { background: var(--hover-bg); }
.note-context-menu .context-delete { color: var(--danger); }
.context-menu-divider { height: 1px; margin: 3px 4px; background: var(--line); }
.editor-surface { display: flex; flex: 1; min-height: 0; flex-direction: column; overflow: hidden; padding: 0; }
.markdown-editor.md-editor { --md-color: var(--text); --md-bk-color: var(--editor-bg); --md-bk-color-outstand: var(--panel-bg); --md-bk-hover-color: var(--hover-bg); --md-border-color: var(--line); --md-border-hover-color: var(--line); display: flex; flex: 1; min-height: 0; height: auto; flex-direction: column; overflow: hidden; border: 0; border-radius: 0; background: var(--editor-bg); }
.markdown-editor.md-editor[data-theme="dark"] { --md-color: var(--text); --md-bk-color: var(--editor-bg); --md-bk-color-outstand: var(--panel-bg); --md-bk-hover-color: var(--hover-bg); --md-border-color: var(--line); --md-border-hover-color: var(--line); }
.markdown-editor .md-editor-toolbar-wrapper { flex: 0 0 auto; }
.markdown-editor .md-editor-toolbar { min-height: 41px; padding: 4px 11px; border-bottom: 1px solid var(--line); background: var(--editor-bg); }
.markdown-editor.md-editor .md-editor-content { display: flex; flex: 1; min-height: 0; height: auto; overflow: hidden; }
.markdown-editor.md-editor .md-editor-content-wrapper { display: flex; flex: 1; min-width: 0; min-height: 0; height: auto; overflow: hidden; }
.markdown-editor.md-editor .md-editor-custom-scrollbar { display: flex; flex: 0 0 auto; min-width: 0; min-height: 0; height: auto; flex-direction: column; overflow: hidden; }
.markdown-editor.md-editor .md-editor-resize-operate { z-index: 4; width: 10px; margin-inline-start: -5px; background: transparent; }
.markdown-editor.md-editor .md-editor-resize-operate::after { content: ""; position: absolute; inset-block: 0; inset-inline-start: 4px; width: 2px; background: var(--line); }
.markdown-editor.md-editor .md-editor-input-wrapper,
.markdown-editor.md-editor .cm-editor { display: flex; flex: 1; min-height: 0; height: auto; flex-direction: column; overflow: hidden; }
.markdown-editor .md-editor-input-wrapper { padding: 0; }
.markdown-editor.md-editor .cm-scroller,
.markdown-editor.md-editor .cm-content,
.markdown-editor.md-editor .cm-line,
.markdown-editor.md-editor .ͼ1 .cm-scroller {
  font-family: var(--note-font-family) !important;
  font-size: var(--note-font-size) !important;
  font-weight: 500;
  line-height: 1.65 !important;
}
.markdown-editor.md-editor .cm-scroller,
.markdown-editor.md-editor .md-editor-preview-wrapper { flex: 1; min-height: 0; height: auto; overflow-x: hidden; overflow-y: scroll; overscroll-behavior: contain; background: var(--editor-bg); }
.markdown-editor.md-editor .cm-scroller { scrollbar-width: thin; }
.markdown-editor.md-editor .cm-scroller::-webkit-scrollbar { display: block; width: 10px; height: 10px; }
.markdown-editor.md-editor .md-editor-preview-wrapper { scrollbar-width: none !important; }
.markdown-editor.md-editor .md-editor-preview-wrapper::-webkit-scrollbar { display: none !important; width: 0 !important; height: 0 !important; }
.markdown-editor.md-editor .md-editor-custom-scrollbar__track,
.markdown-editor.md-editor .md-editor-custom-scrollbar__thumb { display: none !important; }
.markdown-editor.md-editor .md-editor-resize-operate::after { background: transparent; }
.markdown-editor.md-editor .md-editor-preview { padding: 12px 15px; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; font-size: var(--note-font-size); }
.markdown-editor.md-editor .md-editor-preview :where(p, li, h1, h2, h3, h4, h5, h6, blockquote, td, th) { font-family: inherit; }
.markdown-preview.md-editor-previewOnly { flex: 1; min-height: 0; height: 100%; overflow: auto; overscroll-behavior: contain; scrollbar-width: thin; padding: 45px max(35px, 8%); background: var(--editor-bg); color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; font-size: var(--note-font-size); }
.markdown-preview.md-editor-previewOnly .md-editor-preview :where(p, li, h1, h2, h3, h4, h5, h6, blockquote, td, th) { font-family: inherit; }
.markdown-preview.md-editor-previewOnly::-webkit-scrollbar { display: block; width: 10px; height: 10px; }
.error-banner { padding: 8px 18px; border-bottom: 1px solid var(--line); background: var(--panel-bg); color: var(--danger); font-size: 13px; }

.welcome-state { display: flex; flex: 1; flex-direction: column; align-items: center; justify-content: center; padding: 35px; text-align: center; }
.welcome-mark { display: grid; width: 49px; height: 49px; place-items: center; margin-bottom: 19px; border: 1px solid var(--line); border-radius: 15px; background: var(--accent-soft); color: var(--accent); font-family: Georgia, serif; font-size: 29px; font-weight: 700; }
.logo-welcome { width: 54px; height: 54px; border: 0; border-radius: 0; background: transparent; object-fit: contain; }
.welcome-eyebrow { margin: 0 0 10px; color: var(--accent); font-size: 12px; font-weight: 700; letter-spacing: 1px; text-transform: uppercase; }
.welcome-create { margin-top: 12px; }
.welcome-state h2 { margin: 0; font-size: clamp(22px, 2.5vw, 31px); font-weight: 650; letter-spacing: -1px; line-height: 1.2; }
.welcome-state > p:not(.welcome-eyebrow) { max-width: 380px; margin: 12px 0 20px; color: var(--muted); font-size: 14px; line-height: 1.7; }
.primary-button { display: inline-flex; align-items: center; gap: 13px; padding: 10px 14px; border: 0; border-radius: 6px; background: var(--text); color: var(--editor-bg); font-size: 13px; font-weight: 600; cursor: pointer; }
.primary-button:hover { filter: brightness(.92); }
.primary-button span { font-size: 15px; }
.error-mark { border-color: var(--line); background: var(--panel-bg); color: var(--danger); }

.modal-backdrop { position: fixed; z-index: 20; inset: 0; display: grid; place-items: center; padding: 20px; background: #0006; }
.settings-modal { width: min(430px, 100%); max-height: min(86vh, 760px); overflow: auto; padding: 22px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel-bg); color: var(--text); box-shadow: 0 20px 70px #0004; }
.ai-key-status { margin: 8px 0 0; }
.ai-key-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
#ai-model { margin-bottom: 10px; }
.settings-header { display: flex; align-items: flex-start; justify-content: space-between; padding-bottom: 15px; border-bottom: 1px solid var(--line); }
.settings-eyebrow { margin: 0 0 5px; color: var(--muted); font-size: 11px; font-weight: 700; letter-spacing: 1px; }
.settings-header h2 { margin: 0; font-size: 18px; font-weight: 650; }
.close-settings { font-size: 22px; }
.settings-section { padding: 17px 0; border-bottom: 1px solid var(--line); }
.settings-section h3 { margin: 0 0 5px; font-size: 14px; font-weight: 650; }
.settings-section p { margin: 0 0 12px; color: var(--muted); font-size: 12px; }
.appearance-options { display: grid; grid-template-columns: repeat(3, 1fr); gap: 7px; }
.appearance-options button { display: flex; height: 38px; align-items: center; justify-content: center; gap: 6px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); color: var(--muted); font-size: 13px; cursor: pointer; }
.appearance-options button.chosen { border-color: var(--accent); background: var(--accent-soft); color: var(--text); }
.appearance-options button span { font-size: 14px; }
.setting-label, .size-label { display: flex; align-items: center; justify-content: space-between; margin: 11px 0 6px; color: var(--muted); font-size: 12px; }
.settings-select { width: 100%; height: 36px; padding: 0 9px; border: 1px solid var(--line); border-radius: 6px; outline-color: var(--accent); background: var(--editor-bg); color: var(--text); font-size: 13px; }
.size-label strong { color: var(--text); font-size: 12px; font-weight: 600; }
.size-slider { width: 100%; accent-color: var(--accent); cursor: pointer; }
.accent-section { padding-bottom: 15px; }
.accent-options { display: flex; gap: 9px; }
.accent-swatch { display: grid; width: 29px; height: 29px; place-items: center; border: 1px solid transparent; border-radius: 50%; background: transparent; cursor: pointer; }
.accent-swatch.chosen { border-color: var(--text); }
.accent-swatch span { width: 17px; height: 17px; border: 1px solid #0002; border-radius: 50%; }
.settings-footer { display: flex; align-items: center; justify-content: space-between; padding-top: 16px; }
.reset-button { padding: 7px 0; border: 0; background: transparent; color: var(--muted); font-size: 12px; cursor: pointer; }
.reset-button:hover { color: var(--text); }
.done-button { padding: 8px 14px; border: 0; border-radius: 6px; background: var(--text); color: var(--editor-bg); font-size: 13px; font-weight: 600; cursor: pointer; }
.done-button:disabled { opacity: .5; cursor: default; }
.folder-modal { display: block; }
.folder-modal > .setting-label { margin-top: 17px; }
.folder-parent-hint { margin: 8px 0 0; color: var(--muted); font-size: 12px; }
.folder-error { margin-top: 9px; color: var(--danger); font-size: 12px; }
.folder-delete-path { overflow-wrap: anywhere; padding: 9px 10px; margin: 17px 0 10px; border: 1px solid var(--line); border-radius: 6px; background: var(--editor-bg); color: var(--text); font-size: 13px; }
.folder-delete-warning { margin: 0; color: var(--muted); font-size: 13px; line-height: 1.6; }
.delete-confirm-button { display: inline-flex; align-items: center; gap: 6px; padding: 8px 12px; border: 0; border-radius: 6px; background: var(--brand-red); color: #fff; font-size: 13px; font-weight: 600; cursor: pointer; }
.delete-confirm-button:disabled { opacity: .55; cursor: default; }

.drag-ghost { position: fixed; z-index: 50; max-width: 240px; padding: 7px 12px; border-radius: 999px; background: var(--accent); color: var(--accent-foreground); font-size: 13px; font-weight: 650; pointer-events: none; transform: translate(14px, 16px); box-shadow: 0 8px 24px #0003; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

@media (max-width: 1120px) {
  .app-shell { grid-template-columns: 200px 260px minmax(0, 1fr); }
  .document-header { padding: 0 14px; }
}
</style>
