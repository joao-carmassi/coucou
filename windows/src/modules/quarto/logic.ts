// Mochi's room, the pure part (no DOM, so Node tests load it): where Mochi stands, the weather at the window,
// the plant, the frames on the wall. Ported from upstream Coucou (core/room.ts, MochiRoom.swift on the Mac),
// rewired to what this fork has: the pills' moods and the integrations' "integration" events.
import type { BotStateName } from "../../core/layout";

// ── Where Mochi stands ───────────────────────────────────────────────────────

export type Spot = "door" | "desk" | "bed";

const BUSY: readonly string[] = ["working", "thinking", "searching"];
const ASKING: readonly string[] = ["ask", "alert"];

/** The door first (someone waits for you), then the desk, then the bed. */
export function spot(waiting: boolean, busy: boolean): Spot {
  if (waiting) return "door";
  if (busy) return "desk";
  return "bed";
}

/** What the pills say: someone asks (a pill in "ask"/"alert"), someone works. `asker` = the first pill asking. */
export function readPills(pills: readonly { id: string; mood: string }[]): { busy: boolean; asker: string | null } {
  return {
    busy: pills.some((p) => BUSY.includes(p.mood)),
    asker: pills.find((p) => ASKING.includes(p.mood))?.id ?? null,
  };
}

/** The face Mochi makes where he stands. */
export function mochiState(where: Spot): BotStateName {
  return where === "door" ? "ask" : where === "bed" ? "sleeping" : "working";
}

// ── The window ───────────────────────────────────────────────────────────────

export type Weather = "sun" | "cloudy" | "rain" | "storm" | "clear";
export type Ci = "success" | "pending" | "failure";

/** `ci`: the CI of the repos. `deploys`: the Vercel states, newest first. The worst news wins. */
export function weather(ci: readonly Ci[], deploys: readonly string[]): Weather {
  const last = deploys[0]?.toUpperCase();
  if (last === "ERROR") return "storm";
  if (ci.includes("failure")) return "rain";
  const deploying = last !== undefined && ["BUILDING", "QUEUED", "INITIALIZING"].includes(last);
  if (ci.includes("pending") || deploying) return "cloudy";
  if (ci.includes("success") || last === "READY") return "sun";
  return "clear";
}

/** Night from 20:00 to 6:59. */
export function isNight(hour: number): boolean {
  return hour >= 20 || hour < 7;
}

export const WEATHER_TEXT: Record<Weather, string> = {
  sun: "Tudo verde: CI e deploys passando",
  cloudy: "Nublado: um build ou deploy rodando",
  rain: "Chuva: um CI falhou",
  storm: "Tempestade: o último deploy falhou",
  clear: "Céu limpo: nada de CI ou deploy por aqui",
};

// ── The plant ────────────────────────────────────────────────────────────────

/** "2026-12-05", local. */
export function dayKey(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** Days in a row with an agent at work, ending today or yesterday (today counts while you have not started yet). */
export function streak(days: readonly string[], today: Date): number {
  const worked = new Set(days);
  let day = new Date(today.getFullYear(), today.getMonth(), today.getDate());
  const back = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate() - 1);
  if (!worked.has(dayKey(day))) {
    day = back(day);
    if (!worked.has(dayKey(day))) return 0;
  }
  let count = 0;
  while (worked.has(dayKey(day))) {
    count += 1;
    day = back(day);
  }
  return count;
}

/** The kept list with `today` added once, the last 60 days only (setting quartoDays). */
export function addDay(days: readonly string[], today: Date): string[] {
  const key = dayKey(today);
  return days.includes(key) ? [...days] : [...days, key].sort().slice(-60);
}

export type Plant = "seed" | "sprout" | "leafy" | "bloom";

/** Grows with the streak: a seed, then a sprout (1 day), leaves (3), a flower (7). */
export function plant(days: number): Plant {
  if (days < 1) return "seed";
  if (days < 3) return "sprout";
  if (days < 7) return "leafy";
  return "bloom";
}

// ── What the integrations send ───────────────────────────────────────────────

/** The last `data` of each integration (`integration` event), by provider id. */
export type IntegrationData = Record<string, Record<string, unknown>>;

const arr = (v: unknown): Record<string, unknown>[] =>
  Array.isArray(v) ? v.filter((x): x is Record<string, unknown> => !!x && typeof x === "object") : [];
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const str = (v: unknown): string => (typeof v === "string" ? v : "");

const asCi = (s: string): Ci | null =>
  s === "success" ? "success" : s === "failure" ? "failure" : s === "pending" || s === "running" ? "pending" : null;

/** The CI states the window weighs: GitHub's last run of the 5 most recently pushed repos, GitLab's and Gitea's default branches. */
export function ciStates(d: IntegrationData): Ci[] {
  const gh = arr(d.integration_github?.repos).slice(0, 5).map((r) => asCi(str((r.build as Record<string, unknown> | null)?.state)));
  const forges = ["integration_gitlab", "integration_gitea"].flatMap((id) => arr(d[id]?.ci).map((r) => asCi(str(r.ci))));
  return [...gh, ...forges].filter((c): c is Ci => c !== null);
}

/** Vercel's deployments, newest first, cancelled ones left out. */
export function deploys(d: IntegrationData): { state: string; createdAt: number; project: string }[] {
  return arr(d.integration_vercel?.deployments)
    .filter((x) => str(x.state) !== "CANCELED")
    .map((x) => ({ state: str(x.state), createdAt: num(x.createdAt), project: str(x.projectName) }))
    .sort((a, b) => b.createdAt - a.createdAt);
}

export function roomWeather(d: IntegrationData): Weather {
  return weather(ciStates(d), deploys(d).map((x) => x.state));
}

// ── The frames on the wall ───────────────────────────────────────────────────

export type RoomToolId = "stripe" | "github" | "vercel" | "n8n" | "calcom";

export interface RoomTool { id: RoomToolId; provider: string; name: string; color: string; url: string }

export const ROOM_TOOLS: readonly RoomTool[] = [
  { id: "stripe", provider: "integration_stripe", name: "Stripe", color: "#635BFF", url: "https://dashboard.stripe.com/payments" },
  { id: "github", provider: "integration_github", name: "GitHub", color: "#F5F6F8", url: "https://github.com" },
  { id: "vercel", provider: "integration_vercel", name: "Vercel", color: "#F5F6F8", url: "https://vercel.com/dashboard" },
  { id: "n8n", provider: "integration_n8n", name: "n8n", color: "#EA4B71", url: "" },
  { id: "calcom", provider: "integration_calcom", name: "Cal.com", color: "#F5F6F8", url: "https://app.cal.com/bookings/upcoming" },
];

export interface RoomFrame { tool: RoomTool; value: string; label: string; dot: "green" | "red" | null }

const sameDay = (ms: number, now: Date) => dayKey(new Date(ms)) === dayKey(now);

/** Amounts in cents: only today's succeeded payments count. */
export function paidToday(payments: Record<string, unknown>[], now: Date): number {
  return payments.filter((p) => str(p.status) === "succeeded" && sameDay(num(p.createdAt), now)).reduce((n, p) => n + num(p.amount), 0);
}

/** "1.2k" for the stars on a frame. */
export function shortCount(n: number): string {
  if (n < 1000) return String(n);
  const k = n / 1000;
  const text = k < 10 ? k.toFixed(1) : k.toFixed(0);
  return `${text.endsWith(".0") ? text.slice(0, -2) : text}k`;
}

function money(cents: number, currency: string): string {
  try {
    return new Intl.NumberFormat("pt-BR", { style: "currency", currency: currency.toUpperCase(), maximumFractionDigits: 0 }).format(cents / 100);
  } catch {
    return String(Math.round(cents / 100));
  }
}

function frame(tool: RoomTool, d: IntegrationData, now: Date): RoomFrame {
  const data = d[tool.provider];
  switch (tool.id) {
    case "stripe":
      return { tool, value: money(paidToday(arr(data.payments), now), str(data.currency) || "usd"), label: "Hoje", dot: null };
    case "github":
      return { tool, value: `★ ${shortCount(num(data.totalStars))}`, label: "Estrelas", dot: null };
    case "vercel": {
      const last = deploys(d)[0];
      const ok = last?.state === "READY";
      return { tool, value: last ? (ok ? "No ar" : "Falhou") : "–", label: last?.project || "Vercel", dot: last ? (ok ? "green" : "red") : null };
    }
    case "n8n": {
      const status = str(data.status);
      return { tool, value: str(data.workflow) || "–", label: "Última execução", dot: status ? (status === "success" ? "green" : "red") : null };
    }
    case "calcom": {
      const next = arr(data.bookings).map((b) => new Date(str(b.start)).getTime())
        .filter((ms) => ms > now.getTime() && sameDay(ms, now)).sort((a, b) => a - b)[0];
      const value = next === undefined ? "–" : new Date(next).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
      return { tool, value, label: "Próxima chamada", dot: null };
    }
  }
}

/** One slot per tool, in order: null leaves the frame empty (that integration has sent nothing). */
export function frames(d: IntegrationData, now: Date): (RoomFrame | null)[] {
  return ROOM_TOOLS.map((tool) => (d[tool.provider] && Object.keys(d[tool.provider]).length > 0 ? frame(tool, d, now) : null));
}
