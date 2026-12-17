/**
 * Every global setting the window can edit, and the row for it.
 *
 * One entry per setting: what it is called, its range, and the key it writes.
 * A row is built fresh each time it is asked for, so the same setting may be
 * shown in two places (a plugin's card and the Motion section) without one of them
 * stealing the other's DOM node — which is how a row used to vanish from a card
 * the moment that card re-rendered.
 */

import type { FloatSettings } from "../widgets/lib";
import { el } from "./dom";
import { settings, updateSettings } from "./store";

/** Settings whose value is a number (`disabled` is a list, so it is neither). */
type NumericKey = {
  [K in keyof FloatSettings]: FloatSettings[K] extends number ? K : never;
}[keyof FloatSettings];

/** Settings whose value is a choice between fixed words. */
type ChoiceKey = {
  [K in keyof FloatSettings]: FloatSettings[K] extends string ? K : never;
}[keyof FloatSettings];

export interface NumberParam {
  key: NumericKey;
  label: string;
  min: number;
  max: number;
  step: number;
  unit?: string;
}

export interface ChoiceParam {
  key: ChoiceKey;
  label: string;
  options: string[];
}

export const NUMBER_PARAMS: NumberParam[] = [
  { key: "gravity", label: "gravity", min: 0, max: 5000, step: 50 },
  { key: "bounce", label: "bounce", min: 0, max: 0.9, step: 0.05 },
  { key: "float_amplitude", label: "float height", min: 0, max: 16, step: 0.5, unit: "px" },
  { key: "float_period", label: "float period", min: 2, max: 30, step: 1, unit: "s" },
  { key: "float_spread", label: "wave spread", min: 0, max: 100, step: 1, unit: "%" },
  { key: "animated_ratio", label: "icons that float", min: 0, max: 100, step: 10, unit: "%" },
  { key: "viz_gain", label: "viz gain", min: 0.2, max: 3, step: 0.1, unit: "x" },
  { key: "viz_fps", label: "viz fps", min: 5, max: 60, step: 5, unit: "fps" },
  { key: "sysmon_interval", label: "sysmon refresh", min: 250, max: 5000, step: 250, unit: "ms" },
];

export const CHOICE_PARAMS: ChoiceParam[] = [
  { key: "single_click", label: "single click", options: ["drop", "hop", "nothing"] },
  { key: "double_click", label: "double click", options: ["launch", "drop", "nothing"] },
  { key: "animation_mode", label: "animation mode", options: ["wave", "sync", "gentle", "static"] },
];

export function numberParam(key: string): NumberParam | undefined {
  return NUMBER_PARAMS.find((p) => p.key === key);
}

export function choiceParam(key: string): ChoiceParam | undefined {
  return CHOICE_PARAMS.find((p) => p.key === key);
}

let paramRowSeq = 0;

function label(text: string, htmlFor?: string): HTMLLabelElement {
  const node = el("label", "slider-label", text);
  if (htmlFor) node.htmlFor = htmlFor;
  return node;
}

/**
 * The nearest value the control can actually hold. A range input snaps to its
 * step grid the moment it is given a value, so a row that showed the raw
 * setting could disagree with its own handle — a migrated `float_spread` of 12%
 * on a slider stepping by 5 rendered the handle at 10 with the label reading
 * "12%", and the first touch of the handle then wrote 10: a setting the user
 * never meant to move. Display and write the value the control shows.
 */
function snapToStep(value: number, def: NumberParam): number {
  if (!Number.isFinite(value)) return def.min;
  const stepped = def.min + Math.round((value - def.min) / def.step) * def.step;
  return Number(Math.min(def.max, Math.max(def.min, stepped)).toFixed(4));
}

/** A slider row, live: dragging it writes the setting (debounced). */
export function numberRow(key: string, def = numberParam(key)): HTMLElement | undefined {
  if (!def) return undefined;
  const value = snapToStep(settings()[def.key], def);
  const row = el("div", "slider-row");
  const id = `param-${def.key}-${++paramRowSeq}`;
  const input = el("input", "");
  input.id = id;
  input.type = "range";
  input.min = String(def.min);
  input.max = String(def.max);
  input.step = String(def.step);
  input.value = String(value);
  const shown = el("span", "slider-val", def.unit ? `${value}${def.unit}` : String(value));
  input.addEventListener("input", () => {
    const next = Number(input.value);
    shown.textContent = def.unit ? `${next}${def.unit}` : String(next);
    void updateSettings({ [def.key]: next } as Partial<FloatSettings>);
  });
  row.append(label(def.label, id), input, shown);
  return row;
}

/** A dropdown row, live: choosing writes the setting straight away. */
export function choiceRow(key: string, def = choiceParam(key)): HTMLElement | undefined {
  if (!def) return undefined;
  const row = el("div", "slider-row");
  const id = `param-${def.key}-${++paramRowSeq}`;
  const select = el("select", "select");
  select.id = id;
  for (const option of def.options) {
    const opt = document.createElement("option");
    opt.value = option;
    opt.textContent = option;
    select.append(opt);
  }
  select.value = settings()[def.key];
  select.addEventListener(
    "change",
    () => void updateSettings({ [def.key]: select.value }, { now: true }),
  );
  row.append(label(def.label, id), select);
  return row;
}

/**
 * A row for a shared setting, by name — what a plugin asks for through
 * `PluginSettingsContext.getSharedRow`. Unknown names return `undefined`, so a
 * plugin asking for a setting this build does not have draws nothing rather
 * than an empty row.
 */
export function sharedRow(name: string): HTMLElement | undefined {
  return numberRow(name) ?? choiceRow(name);
}
