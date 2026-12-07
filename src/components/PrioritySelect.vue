<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { Check, ChevronDown } from "@lucide/vue";

const props = defineProps<{
  modelValue: string;
  emptyLabel: string;
  disabled?: boolean;
  extra?: string | null;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: string];
}>();

const tones = [
  { value: "", tone: "none" },
  { value: "low", label: "Baja", tone: "low" },
  { value: "normal", label: "Normal", tone: "normal" },
  { value: "high", label: "Alta", tone: "high" },
  { value: "urgent", label: "Urgente", tone: "urgent" },
] as const;

const options = computed(() => {
  const items: { value: string; label: string; tone: string }[] = tones.map((item) => ({
    value: item.value,
    label: "label" in item ? item.label : props.emptyLabel,
    tone: item.tone,
  }));
  const extra = props.extra?.trim();
  if (extra && !items.some((item) => item.value === extra)) {
    items.push({ value: extra, label: extra, tone: "custom" });
  }
  return items;
});

const current = computed(
  () => options.value.find((item) => item.value === props.modelValue) ?? options.value[0],
);

const open = ref(false);
const root = ref<HTMLElement | null>(null);
const activeIndex = ref(0);
const menuStyle = ref({ top: "0px", left: "0px" });

function placeMenu() {
  const rect = root.value?.getBoundingClientRect();
  if (!rect) return;
  const width = 188;
  const height = options.value.length * 34 + 10;
  const left = Math.min(Math.max(8, rect.left), window.innerWidth - width - 8);
  const below = window.innerHeight - rect.bottom;
  const top = below < height && rect.top > height ? rect.top - height - 6 : rect.bottom + 6;
  menuStyle.value = { top: `${top}px`, left: `${left}px` };
}

function detach() {
  window.removeEventListener("pointerdown", onPointerDown, true);
  window.removeEventListener("keydown", onKey, true);
  window.removeEventListener("resize", close, true);
  window.removeEventListener("scroll", close, true);
}

function close() {
  open.value = false;
  detach();
}

function toggle() {
  if (props.disabled) return;
  if (open.value) {
    close();
    return;
  }
  activeIndex.value = Math.max(
    0,
    options.value.findIndex((item) => item.value === props.modelValue),
  );
  open.value = true;
  placeMenu();
  window.addEventListener("pointerdown", onPointerDown, true);
  window.addEventListener("keydown", onKey, true);
  window.addEventListener("resize", close, true);
  window.addEventListener("scroll", close, true);
}

function onPointerDown(event: PointerEvent) {
  const target = event.target;
  if (!(target instanceof Node)) return;
  if (root.value?.contains(target)) return;
  if (target instanceof Element && target.closest(".priority-menu")) return;
  close();
}

function choose(value: string) {
  emit("update:modelValue", value);
  close();
}

function onKey(event: KeyboardEvent) {
  if (!open.value) return;
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    close();
    return;
  }
  if (event.key === "ArrowDown") {
    event.preventDefault();
    event.stopPropagation();
    activeIndex.value = Math.min(options.value.length - 1, activeIndex.value + 1);
    return;
  }
  if (event.key === "ArrowUp") {
    event.preventDefault();
    event.stopPropagation();
    activeIndex.value = Math.max(0, activeIndex.value - 1);
    return;
  }
  if (event.key === "Enter") {
    event.preventDefault();
    event.stopPropagation();
    const option = options.value[activeIndex.value];
    if (option) choose(option.value);
  }
}

onBeforeUnmount(close);
</script>

<template>
  <div ref="root" class="priority-select" :class="`tone-${current?.tone ?? 'none'}`">
    <button
      type="button"
      class="priority-trigger"
      :class="`tone-${current?.tone ?? 'none'}`"
      :disabled="disabled"
      aria-haspopup="listbox"
      :aria-expanded="open"
      aria-label="Prioridad"
      @click.stop="toggle"
    >
      <span class="priority-dot" aria-hidden="true"></span>
      <span>{{ current?.label }}</span>
      <ChevronDown class="priority-chevron" :class="{ open }" :size="13" :stroke-width="2" aria-hidden="true" />
    </button>
    <Teleport to="body">
      <div
        v-if="open"
        class="priority-menu"
        role="listbox"
        aria-label="Prioridad"
        :style="menuStyle"
        @click.stop
      >
        <button
          v-for="(option, index) in options"
          :key="option.value || 'empty'"
          type="button"
          class="priority-option"
          :class="[`tone-${option.tone}`, { selected: option.value === modelValue, active: index === activeIndex }]"
          role="option"
          :aria-selected="option.value === modelValue"
          @mouseenter="activeIndex = index"
          @click="choose(option.value)"
        >
          <span class="priority-dot" aria-hidden="true"></span>
          <span>{{ option.label }}</span>
          <Check v-if="option.value === modelValue" :size="14" :stroke-width="2.2" aria-hidden="true" />
        </button>
      </div>
    </Teleport>
  </div>
</template>

<style>
.priority-select { position: relative; display: inline-flex; }
.priority-trigger {
  display: inline-flex;
  height: 28px;
  align-items: center;
  gap: 7px;
  padding: 0 8px 0 9px;
  border: 1px solid var(--line);
  border-radius: 999px;
  background: var(--editor-bg);
  color: var(--muted);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
}
.priority-trigger:disabled { opacity: .45; cursor: default; }
.priority-trigger:not(.tone-none) {
  border-color: color-mix(in srgb, var(--dot) 42%, var(--line));
  background: color-mix(in srgb, var(--dot) 14%, var(--editor-bg));
  color: color-mix(in srgb, var(--dot) 72%, var(--text));
}
.priority-chevron { color: currentColor; opacity: .7; transition: transform .15s ease; }
.priority-chevron.open { transform: rotate(180deg); }
.priority-dot {
  width: 8px;
  height: 8px;
  flex: 0 0 8px;
  border-radius: 50%;
  background: var(--dot);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--dot) 20%, transparent);
}
.tone-none { --dot: #b0b0b0; }
.tone-low { --dot: #3b6fe0; }
.tone-normal { --dot: #6d727c; }
.tone-high { --dot: #d4880c; }
.tone-urgent { --dot: #e02027; }
.tone-custom { --dot: var(--accent); }
:root[data-theme="dark"] .tone-none { --dot: #8d8d8d; }
:root[data-theme="dark"] .tone-low { --dot: #8eb0ff; }
:root[data-theme="dark"] .tone-normal { --dot: #c5cad3; }
:root[data-theme="dark"] .tone-high { --dot: #f0b429; }
:root[data-theme="dark"] .tone-urgent { --dot: #ff7278; }
.priority-menu {
  position: fixed;
  z-index: 45;
  display: flex;
  width: 188px;
  flex-direction: column;
  gap: 2px;
  padding: 5px;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--panel-bg);
  box-shadow: 0 14px 36px #0003;
}
.priority-option {
  display: flex;
  height: 32px;
  align-items: center;
  gap: 8px;
  padding: 0 8px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--text);
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}
.priority-option span:nth-child(2) { flex: 1; }
.priority-option svg { color: var(--dot); }
.priority-option.selected,
.priority-option.active {
  background: color-mix(in srgb, var(--dot) 16%, var(--panel-bg));
}
.priority-option.tone-none { color: var(--muted); }
</style>
