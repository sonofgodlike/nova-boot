// Animation settings: easings, their checks and the live preview's clock. Mirrors
// bootloader/nova-render/src/motion.rs, theme.rs (`check_animation`) and anim.rs (`Animator`).
// No DOM and no Tauri here, so all of it is unit-tested.

import { widgetsUseClock } from "./widgets";
import { EASINGS, MOTION_LIMITS, type Problem, type Theme } from "./model";

/** Bezier control points in thousandths `[x1, y1, x2, y2]`. */
export type Bezier = [number, number, number, number];

export const EASING_NAMES: readonly string[] = Object.keys(EASINGS);

/** Thousandths of `f`, rounded half away from zero, as motion.rs does. */
const thousandths = (f: number) => Math.trunc(f * 1000 + (f < 0 ? -0.5 : 0.5));

/**
 * The control points of `easing` (a preset name or `cubic-bezier(x1,y1,x2,y2)` with x in 0..1 and
 * y in -2..3), or `null` when nova-render would refuse it (motion.rs `Easing::parse`).
 */
export function parseEasing(easing: string): Bezier | null {
  const preset = EASINGS[easing];
  if (preset && Object.prototype.hasOwnProperty.call(EASINGS, easing)) return [...preset] as Bezier;
  if (!easing.startsWith("cubic-bezier(") || !easing.endsWith(")")) return null;
  const parts = easing.slice("cubic-bezier(".length, -1).split(",");
  if (parts.length !== 4) return null;
  const out: number[] = [];
  for (const [i, part] of parts.entries()) {
    const text = part.trim();
    // Rust's f32 parser: digits with an optional sign, point and exponent; no hex, no "Infinity".
    if (!/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(text)) return null;
    const f = Number(text);
    const ok = i % 2 === 0 ? f >= 0 && f <= 1 : f >= -2 && f <= 3;
    if (!ok) return null;
    out.push(thousandths(f));
  }
  return out as Bezier;
}

/** `cubic-bezier(x1,y1,x2,y2)` for points in thousandths, numbers written as short as they go. */
export function bezierText(p: Bezier): string {
  return `cubic-bezier(${p.map((v) => String(v / 1000)).join(",")})`;
}

/** The preset name with these points, or `null`. */
export function presetName(p: Bezier): string | null {
  return EASING_NAMES.find((n) => EASINGS[n].every((v, i) => v === p[i])) ?? null;
}

/** A number for one control point (`index` 0-3) kept in its range and to thousandths. */
export function clampPoint(index: number, value: number): number | null {
  if (!Number.isFinite(value)) return null;
  const [lo, hi] = index % 2 === 0 ? [0, 1] : [-2, 3];
  return thousandths(Math.min(hi, Math.max(lo, value))) / 1000;
}

/** Where `value` must be within [min, max] (theme.rs `check_range`). */
function range(out: Problem[], path: string, value: number, min: number, max: number): void {
  if (!Number.isInteger(value) || value < min || value > max) out.push({ path, message: `must be a number from ${min} to ${max}, not ${value}` });
}

function easing(out: Problem[], path: string, value: string): void {
  if (parseEasing(value) === null) out.push({ path, message: `must be an easing name or cubic-bezier(x1,y1,x2,y2), not "${value}"` });
}

/** What nova-render refuses in the animation, live background and grid settings, in plain words. */
export function motionProblems(theme: Theme): Problem[] {
  const L = MOTION_LIMITS;
  const out: Problem[] = [];
  const e = theme.background.effect;
  if (e) {
    range(out, "background.effect.speed", e.speed, L.minSpeed, L.maxSpeed);
    range(out, "background.effect.density", e.density, 1, 100);
    range(out, "background.effect.seed", e.seed, 0, 4294967295);
    if (e.colors.length > L.maxEffectColors) out.push({ path: "background.effect.colors", message: `${e.colors.length} colours, at most ${L.maxEffectColors} allowed` });
  }
  const a = theme.animation;
  range(out, "animation.speed", a.speed, L.minSpeed, L.maxSpeed);
  range(out, "animation.entrance.duration_ms", a.entrance.duration_ms, 0, L.maxDurationMs);
  range(out, "animation.entrance.stagger_ms", a.entrance.stagger_ms, 0, L.maxStaggerMs);
  range(out, "animation.entrance.distance", a.entrance.distance, 0, L.maxDistance);
  easing(out, "animation.entrance.easing", a.entrance.easing);
  range(out, "animation.highlight.duration_ms", a.highlight.duration_ms, 0, L.maxDurationMs);
  easing(out, "animation.highlight.easing", a.highlight.easing);
  range(out, "animation.selected.icon_scale", a.selected.icon_scale, 100, L.maxIconScale);
  range(out, "animation.selected.duration_ms", a.selected.duration_ms, 0, L.maxDurationMs);
  easing(out, "animation.selected.easing", a.selected.easing);
  range(out, "animation.idle.period_ms", a.idle.period_ms, L.minPeriodMs, L.maxPeriodMs);
  range(out, "animation.idle.amount", a.idle.amount, 0, 100);
  range(out, "animation.exit.duration_ms", a.exit.duration_ms, 0, L.maxDurationMs);
  easing(out, "animation.exit.easing", a.exit.easing);
  range(out, "menu.columns", theme.menu.columns, 1, L.maxColumns);
  return out;
}

/** True when a title, countdown or hint shows the clock. */
export function usesClock(theme: Theme): boolean {
  return [theme.title, theme.countdown, theme.hint].some((el) => el !== null && el.text.includes("{time}")) || widgetsUseClock(theme);
}

// ---------------------------------------------------------------------------------------------
// The preview's clock: when the menu appeared, the selection changed and an entry was launched,
// in real milliseconds, as anim.rs `Animator` keeps them. The backend turns them into a pose.

export interface Clock {
  shownAt: number;
  selectedAt: number;
  /** The entry selected before the current one. */
  from: number;
  launchedAt: number | null;
  /** While paused: the moment the picture stays at. */
  pausedAt: number | null;
}

export function newClock(now: number, selected: number): Clock {
  return { shownAt: now, selectedAt: now, from: selected, launchedAt: null, pausedAt: null };
}

/** The time the picture shows: `now`, or when the clock was paused. */
export function clockNow(c: Clock, now: number): number {
  return c.pausedAt ?? now;
}

export function pause(c: Clock, now: number): Clock {
  return c.pausedAt === null ? { ...c, pausedAt: now } : c;
}

/** Carries on from where it was paused: every moment moves on by the time spent paused. */
export function resume(c: Clock, now: number): Clock {
  if (c.pausedAt === null) return c;
  const d = now - c.pausedAt;
  return { shownAt: c.shownAt + d, selectedAt: c.selectedAt + d, from: c.from, launchedAt: c.launchedAt === null ? null : c.launchedAt + d, pausedAt: null };
}

/** `previous` was selected and the selection changed at the clock's time (anim.rs `Animator::select`). */
export function selectionChanged(c: Clock, previous: number, now: number): Clock {
  return { ...c, from: previous, selectedAt: clockNow(c, now) };
}

/** The menu appears again, as at boot: the entrance plays from the start. */
export function replay(c: Clock, selected: number, now: number): Clock {
  const t = clockNow(c, now);
  return { shownAt: t, selectedAt: t, from: selected, launchedAt: null, pausedAt: c.pausedAt === null ? null : t };
}

export function launch(c: Clock, now: number): Clock {
  return { ...c, launchedAt: clockNow(c, now) };
}

/** What `render_preview` takes: the clock's moments as whole milliseconds, never negative. */
export function motionArgs(c: Clock, now: number): { now: number; shownAt: number; selectedAt: number; from: number; launchedAt: number | null } {
  const ms = (v: number) => Math.max(0, Math.floor(v));
  return { now: ms(clockNow(c, now)), shownAt: ms(c.shownAt), selectedAt: ms(c.selectedAt), from: c.from, launchedAt: c.launchedAt === null ? null : ms(c.launchedAt) };
}
