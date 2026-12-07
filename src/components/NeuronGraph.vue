<script setup lang="ts">
import cytoscape, { type Core, type ElementDefinition } from "cytoscape";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
type GraphNote = {
  id: string;
  folder: string;
  title: string;
};

type GraphSynapse = {
  id: string;
  sourceId: string;
  targetId: string;
  relationType: string;
  origin: string;
};

const props = defineProps<{
  notes: GraphNote[];
  synapses: GraphSynapse[];
  activeId: string | null;
  theme: "light" | "dark";
  accent: string;
}>();

const emit = defineEmits<{
  open: [id: string];
}>();

const host = ref<HTMLElement | null>(null);
const hovered = ref("");
let cy: Core | null = null;
let resizeObserver: ResizeObserver | null = null;

const relationLabels: Record<string, string> = {
  connection: "Conexión",
  semantic: "Sentido",
  dependency: "Dependencia",
  inspiration: "Inspiración",
  contradiction: "Contradicción",
  hierarchy: "Jerarquía",
};

const caption = computed(() => {
  if (hovered.value) return hovered.value;
  if (!props.synapses.length) {
    return "Sin relaciones todavía. Enlaza notas con [[Otra nota]] o añade una relación manual.";
  }
  return "Arrastra un nodo para acomodarlo · rueda para zoom · clic para abrir";
});

function cssVar(name: string, fallback: string) {
  const value = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return value || fallback;
}

function elements(): ElementDefinition[] {
  const ids = new Set(props.notes.map((note) => note.id));
  const degree = new Map<string, number>();
  const edges: ElementDefinition[] = [];
  for (const link of props.synapses) {
    if (!ids.has(link.sourceId) || !ids.has(link.targetId) || link.sourceId === link.targetId) continue;
    degree.set(link.sourceId, (degree.get(link.sourceId) ?? 0) + 1);
    degree.set(link.targetId, (degree.get(link.targetId) ?? 0) + 1);
    const origin = link.origin === "manual" ? "Manual" : link.origin === "wikilink" ? "En el Markdown" : link.origin;
    edges.push({
      data: {
        id: link.id,
        source: link.sourceId,
        target: link.targetId,
        relationType: link.relationType,
        origin: link.origin,
        caption: `${relationLabels[link.relationType] ?? link.relationType} · ${origin}`,
      },
    });
  }
  const nodes: ElementDefinition[] = props.notes.map((note) => ({
    data: {
      id: note.id,
      label: note.title,
      folder: note.folder || "Raíz",
      weight: 1 + (degree.get(note.id) ?? 0),
    },
  }));
  return [...nodes, ...edges];
}

function mountGraph() {
  const container = host.value;
  if (!container) return;
  cy?.destroy();
  const accent = cssVar("--accent", "#252b67");
  const text = cssVar("--text", "#202020");
  const panel = cssVar("--panel-bg", "#ffffff");
  const soft = cssVar("--accent-soft", "#e8e9f2");
  cy = cytoscape({
    container,
    elements: elements(),
    minZoom: 0.28,
    maxZoom: 2.8,
    wheelSensitivity: 0.22,
    boxSelectionEnabled: false,
    style: [
      {
        selector: "node",
        style: {
          shape: "ellipse",
          width: "mapData(weight, 1, 8, 30, 62)",
          height: "mapData(weight, 1, 8, 30, 62)",
          "background-color": accent,
          "background-opacity": 0.96,
          "border-width": 8,
          "border-opacity": 0.2,
          "border-color": accent,
          label: "data(label)",
          color: text,
          "font-size": 14,
          "font-weight": 600,
          "text-valign": "bottom",
          "text-halign": "center",
          "text-margin-y": 9,
          "text-wrap": "ellipsis",
          "text-max-width": "148px",
          "text-background-color": panel,
          "text-background-opacity": 0.9,
          "text-background-padding": "4px",
          "text-background-shape": "roundrectangle",
          "overlay-opacity": 0,
          "underlay-color": soft,
          "underlay-opacity": 0.7,
          "underlay-padding": 8,
          "underlay-shape": "ellipse",
        },
      },
      {
        selector: "node.is-active",
        style: {
          "border-width": 4,
          "border-opacity": 1,
          "border-color": text,
          "underlay-opacity": 0.95,
        },
      },
      {
        selector: "edge",
        style: {
          width: 1.8,
          "line-color": accent,
          opacity: 0.72,
          "curve-style": "bezier",
          "target-arrow-shape": "none",
          "arrow-scale": 0.8,
        },
      },
      { selector: 'edge[relationType = "semantic"]', style: { "line-style": "dashed", "line-color": "#3b6fe0" } },
      { selector: 'edge[relationType = "dependency"]', style: { "target-arrow-shape": "triangle", "line-color": "#d4880c" } },
      { selector: 'edge[relationType = "inspiration"]', style: { "line-style": "dotted", "line-color": "#7a5af8" } },
      { selector: 'edge[relationType = "contradiction"]', style: { "line-color": "#e02027", width: 2.2 } },
      { selector: 'edge[relationType = "hierarchy"]', style: { "target-arrow-shape": "triangle", "line-color": "#0f8a6a" } },
      { selector: 'edge[origin = "manual"]', style: { width: 2.6 } },
    ],
    layout: {
      name: "cose",
      animate: true,
      animationDuration: 700,
      randomize: true,
      fit: true,
      padding: 64,
      nodeRepulsion: 9800,
      idealEdgeLength: 138,
      edgeElasticity: 90,
      gravity: 0.32,
      numIter: 900,
      componentSpacing: 96,
    },
  });
  if (props.activeId) cy.getElementById(props.activeId).addClass("is-active");
  cy.on("tap", "node", (event) => {
    emit("open", event.target.id());
  });
  cy.on("mouseover", "node", (event) => {
    const label = String(event.target.data("label") ?? "");
    const folder = String(event.target.data("folder") ?? "");
    hovered.value = `${label} · ${folder}`;
    container.style.cursor = "pointer";
  });
  cy.on("mouseout", "node", () => {
    hovered.value = "";
    container.style.cursor = "";
  });
  cy.on("mouseover", "edge", (event) => {
    hovered.value = String(event.target.data("caption") ?? "");
  });
  cy.on("mouseout", "edge", () => {
    hovered.value = "";
  });
}

onMounted(() => {
  mountGraph();
  if (host.value) {
    resizeObserver = new ResizeObserver(() => cy?.resize());
    resizeObserver.observe(host.value);
  }
});

watch(
  () => [props.theme, props.accent, props.notes, props.synapses] as const,
  () => mountGraph(),
);

watch(
  () => props.activeId,
  (id) => {
    if (!cy) return;
    cy.nodes().removeClass("is-active");
    if (id) cy.getElementById(id).addClass("is-active");
  },
);

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  cy?.destroy();
  cy = null;
});
</script>

<template>
  <div class="neuron-graph">
    <div ref="host" class="neuron-stage" aria-label="Mapa de conexiones entre notas"></div>
    <p class="neuron-caption">{{ caption }}</p>
  </div>
</template>

<style>
.neuron-graph {
  display: flex;
  flex: 1;
  min-height: 0;
  flex-direction: column;
  background: var(--editor-bg);
}
.neuron-stage {
  flex: 1;
  min-height: 0;
  cursor: grab;
  background:
    radial-gradient(circle at 50% 42%, color-mix(in srgb, var(--accent) 14%, transparent), transparent 62%),
    var(--editor-bg);
}
.neuron-stage:active { cursor: grabbing; }
.neuron-caption {
  margin: 0;
  padding: 8px 18px 14px;
  color: var(--muted);
  font-size: 13px;
  text-align: center;
}
</style>
