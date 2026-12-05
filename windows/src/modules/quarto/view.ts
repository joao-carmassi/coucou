// Mochi's room, the tab: the picture, and on one canvas over it what moves (the sky in the window, the screen, the
// clock, the plant, the door, the light, Mochi) and the five frames. A click on a frame opens its service; a click
// on the lit door opens the session that asks. Ported from upstream Coucou (hub/pages/room.ts); art from upstream.
import roomArt from "./assets/MochiRoom.jpg";
import windowMask from "./assets/MochiRoomWindow.png";
import stripeLogo from "./assets/stripe.svg";
import githubLogo from "./assets/github.svg";
import vercelLogo from "./assets/vercel.svg";
import n8nLogo from "./assets/n8n.svg";
import calcomLogo from "./assets/caldotcom.svg";
import { h } from "../../kit/dom";
import { view } from "../../kit/card";
import { App } from "../../kit/app";
import { command } from "../../kit/tauri";
import type { MochiSprite, ViewContext, ViewHost } from "../../core/moduleApi";
import type { BotStateName } from "../../core/layout";
import { WEATHER_TEXT, type Plant, type RoomFrame, type RoomToolId, type Spot, type Weather } from "./logic";

/** What index.ts hands the scene; read every frame. */
export interface SceneModel {
  spot: Spot;
  mochi: BotStateName;
  weather: Weather;
  night: boolean;
  plant: Plant;
  streak: number;
  frames: (RoomFrame | null)[];
  /** The pill that asks, opened by a click on the door. */
  asker: string | null;
}

export const Room = { model: null as SceneModel | null };

// ── The picture ──────────────────────────────────────────────────────────────

/** Where things are in the picture, in its pixels. */
const ART = { w: 1344, h: 752 };
const WINDOW = { x: 24, y: 80, w: 140, h: 345 };
/** The part of the picture the weather is painted in, around the glass. */
const SKY = { x: 0, y: 60, w: 200, h: 390 };
const SCREEN = { x: 968, y: 269, w: 145, h: 88 };
const CLOCK = { x: 668, y: 143 };
/** The soil in the pot on the shelf. */
const POT = { x: 295, y: 231 };
const DOOR = { x: 1176, y: 52, w: 158, h: 590 };
/** The inside of the five frames on the wall. */
const FRAMES = [433, 520, 607, 694, 780].map((x) => ({ x, y: 232, w: 59, h: 79 }));
/** Mochi's feet at each spot. */
const FEET: Record<Spot, { x: number; y: number }> = {
  bed: { x: 250, y: 452 },
  desk: { x: 962, y: 486 },
  door: { x: 1112, y: 648 },
};
const MOCHI_SIZE = 118;

/** Simple Icons (CC0), tinted in the tool's colour; width over height. */
const LOGOS: Record<RoomToolId, { src: string; ratio: number }> = {
  stripe: { src: stripeLogo, ratio: 1 },
  github: { src: githubLogo, ratio: 1 },
  vercel: { src: vercelLogo, ratio: 1 },
  n8n: { src: n8nLogo, ratio: 24.4 / 10 },
  calcom: { src: calcomLogo, ratio: 24.4 / 5.4 },
};

const image = (src: string) => Object.assign(new Image(), { src });
const ready = (i: HTMLImageElement) => i.complete && i.naturalWidth > 0;

export function buildRoomView(ctx: ViewContext): ViewHost {
  const api = ctx.api;
  const art = image(roomArt);
  const mask = image(windowMask);
  const logos = new Map<RoomToolId, HTMLCanvasElement>();
  const canvas = h("canvas", { style: "position:absolute;inset:0;width:100%;height:100%;cursor:default" }) as HTMLCanvasElement;
  const el = view(canvas);
  el.style.cssText += ";overflow:hidden;border-radius:14px"; // .view is already absolute, inset 0
  const sky = document.createElement("canvas");
  const mochi: MochiSprite = api.mochi.sprite();
  mochi.setState("sleeping", true);
  let feet: { x: number; y: number } | null = null;
  let hop = 0;
  let last = 0;
  // The picture's place in the canvas ("contain"), for the clicks.
  let fit = { s: 1, ox: 0, oy: 0 };

  const toArt = (e: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    return { x: (e.clientX - r.left - fit.ox) / fit.s, y: (e.clientY - r.top - fit.oy) / fit.s };
  };
  const inside = (p: { x: number; y: number }, r: { x: number; y: number; w: number; h: number }) =>
    p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h;
  const hit = (p: { x: number; y: number }): (() => void) | null => {
    const m = Room.model;
    if (!m) return null;
    for (const [i, f] of m.frames.entries()) {
      if (f && inside(p, FRAMES[i])) {
        return () => void (f.tool.id === "n8n" ? command<void>("n8n_open") : App.openUrl(f.tool.url));
      }
    }
    if (m.asker && inside(p, DOOR)) {
      const id = m.asker;
      return () => void api.call("pillOpen", id);
    }
    return null;
  };
  const tip = (p: { x: number; y: number }): string => {
    const m = Room.model;
    if (!m) return "";
    if (inside(p, WINDOW)) return WEATHER_TEXT[m.weather];
    const i = FRAMES.findIndex((r) => inside(p, r));
    const f = i >= 0 ? m.frames[i] : null;
    if (f) return `${f.tool.name}: ${f.value} · ${f.label}`;
    if (inside(p, { x: POT.x - 40, y: POT.y - 80, w: 80, h: 100 })) return m.streak === 1 ? "1 dia seguido com agentes" : `${m.streak} dias seguidos com agentes`;
    if (m.asker && inside(p, DOOR)) return "Alguém pede algo: abrir";
    return "";
  };
  canvas.addEventListener("mousemove", (e) => {
    const p = toArt(e);
    canvas.style.cursor = hit(p) ? "pointer" : "default";
    canvas.title = tip(p);
  });
  canvas.addEventListener("click", (e) => hit(toArt(e))?.());

  /** The logo in the tool's colour, once: the SVG drawn, then the colour kept only where it is opaque. */
  const logo = (id: RoomToolId, color: string): HTMLCanvasElement | null => {
    const done = logos.get(id);
    if (done) return done;
    const img = logoImages[id];
    if (!ready(img)) return null;
    const k = 4;
    const c = document.createElement("canvas");
    c.width = Math.round(LOGOS[id].ratio * 24 * k);
    c.height = 24 * k;
    const g = c.getContext("2d");
    if (!g) return null;
    g.drawImage(img, 0, 0, c.width, c.height);
    g.globalCompositeOperation = "source-in";
    g.fillStyle = color;
    g.fillRect(0, 0, c.width, c.height);
    logos.set(id, c);
    return c;
  };
  const logoImages = Object.fromEntries(Object.entries(LOGOS).map(([id, l]) => [id, image(l.src)])) as Record<RoomToolId, HTMLImageElement>;

  function draw(nowMs: number) {
    const m = Room.model;
    const dt = last ? Math.min(0.1, (nowMs - last) / 1000) : 0;
    last = nowMs;
    const w = canvas.clientWidth, hgt = canvas.clientHeight;
    if (!m || w === 0 || hgt === 0 || !ready(art)) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(hgt * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(hgt * dpr);
    }
    const s = Math.min(w / ART.w, hgt / ART.h);
    fit = { s, ox: (w - ART.w * s) / 2, oy: (hgt - ART.h * s) / 2 };
    const c = canvas.getContext("2d");
    if (!c) return;
    const time = nowMs / 1000;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.clearRect(0, 0, w, hgt);
    c.setTransform(dpr * s, 0, 0, dpr * s, dpr * fit.ox, dpr * fit.oy);
    c.drawImage(art, 0, 0, ART.w, ART.h);
    paintWindow(c, time, m.weather, m.night, dpr * s);
    paintScreen(c, time, m.spot === "desk");
    paintClock(c, new Date());
    paintPlant(c, time, m.plant);
    paintFrames(c, m.frames);
    paintDoor(c, time, m.spot === "door");
    paintLight(c, m.night);
    stepMochi(c, dt, m.spot, m.mochi);
  }

  /** The weather, painted apart and cut to the glass by the window's mask. */
  function paintWindow(c: CanvasRenderingContext2D, time: number, weather: Weather, night: boolean, k: number) {
    if (!ready(mask)) return;
    const sw = Math.ceil(SKY.w * k), sh = Math.ceil(SKY.h * k);
    if (sky.width !== sw || sky.height !== sh) {
      sky.width = sw;
      sky.height = sh;
    }
    const g = sky.getContext("2d");
    if (!g) return;
    g.setTransform(k, 0, 0, k, -SKY.x * k, -SKY.y * k);
    g.globalCompositeOperation = "source-over";
    g.clearRect(SKY.x, SKY.y, SKY.w, SKY.h);
    paintSky(g, time, weather, night);
    g.globalCompositeOperation = "destination-in";
    g.drawImage(mask, 0, 0, ART.w, ART.h);
    g.globalCompositeOperation = "source-over";
    c.drawImage(sky, SKY.x, SKY.y, SKY.w, SKY.h);
  }

  /** Each connected tool in its frame: its logo, today's number, a word. */
  function paintFrames(c: CanvasRenderingContext2D, list: (RoomFrame | null)[]) {
    list.forEach((f, i) => {
      if (!f) return;
      const r = FRAMES[i];
      const cx = r.x + r.w / 2;
      const img = logo(f.tool.id, f.tool.color);
      if (img) {
        const wid = Math.min(17 * LOGOS[f.tool.id].ratio, r.w - 10);
        c.drawImage(img, cx - wid / 2, r.y + 10, wid, wid / LOGOS[f.tool.id].ratio);
      }
      c.textAlign = "center";
      c.textBaseline = "middle";
      c.fillStyle = "#F5F6F8";
      const size = f.value.length > 6 ? 9 : 12;
      c.font = `600 ${size}px "Segoe UI", system-ui, sans-serif`;
      const value = f.value.length > 12 ? `${f.value.slice(0, 11)}…` : f.value;
      const vy = r.y + 46;
      if (f.dot) {
        const tw = c.measureText(value).width;
        c.fillStyle = f.dot === "green" ? "#22C55E" : "#F4505E";
        c.beginPath();
        c.arc(cx - tw / 2 - 5, vy, 2.6, 0, Math.PI * 2);
        c.fill();
        c.fillStyle = "#F5F6F8";
        c.fillText(value, cx + 3, vy);
      } else c.fillText(value, cx, vy);
      c.font = `400 8px "Segoe UI", system-ui, sans-serif`;
      c.fillStyle = "rgba(245,246,248,0.6)";
      const label = f.label.length > 12 ? `${f.label.slice(0, 11)}…` : f.label;
      c.fillText(label, cx, r.y + 63);
    });
  }

  /** Mochi hops to his spot, then takes its face. */
  function stepMochi(c: CanvasRenderingContext2D, dt: number, where: Spot, state: BotStateName) {
    const target = FEET[where];
    const here = feet ?? { ...target };
    const dx = target.x - here.x, dy = target.y - here.y;
    const distance = Math.hypot(dx, dy);
    if (distance > 1) {
      const move = Math.min(distance, 320 * dt);
      here.x += (dx / distance) * move;
      here.y += (dy / distance) * move;
      hop += dt * 12;
      mochi.setState("idle");
    } else {
      here.x = target.x;
      here.y = target.y;
      hop = 0;
      mochi.setState(state);
    }
    feet = here;
    mochi.update(dt);
    const size = MOCHI_SIZE;
    const lift = Math.abs(Math.sin(hop)) * size * 0.08;
    c.fillStyle = "rgba(0,0,0,0.3)";
    c.beginPath();
    c.ellipse(here.x, here.y - size * 0.005, size * 0.26, size * 0.045, 0, 0, Math.PI * 2);
    c.fill();
    c.save();
    c.translate(here.x - size / 2, here.y - size * 0.92 - lift);
    mochi.draw(c, size, size);
    c.restore();
  }

  // The island's loop stops when its own Mochi rests: while the room is open, an invisible overlay keeps it going
  // (its frame returns true) and draws the scene.
  const open = () => api.island.mode() === "expanded" && api.island.view() === "quarto";
  api.island.overlay({
    el: h("i", { style: "display:none" }),
    active: open,
    frame(nowMs) {
      if (!open()) return false;
      draw(nowMs);
      return true;
    },
  });
  return { el, sync: () => api.island.redraw() };
}

// ── What moves, in the picture's pixels ──────────────────────────────────────

function rgba(hex: string, alpha: number): string {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${Math.max(0, Math.min(1, alpha))})`;
}

function paintSky(c: CanvasRenderingContext2D, time: number, weather: Weather, night: boolean) {
  const w = WINDOW;
  let sky: [string, string];
  if (weather === "storm") sky = ["#262B40", "#3D4560"];
  else if (weather === "rain") sky = night ? ["#151C33", "#2B3552"] : ["#4A5A7A", "#7D8CA8"];
  else if (night) sky = ["#0B1430", "#1C2B58"];
  else if (weather === "cloudy") sky = ["#7FA6D8", "#C9D8EC"];
  else sky = ["#5AA8FF", "#BFE2FF"];
  const grad = c.createLinearGradient(0, w.y, 0, w.y + w.h);
  grad.addColorStop(0, sky[0]);
  grad.addColorStop(1, sky[1]);
  c.fillStyle = grad;
  c.fillRect(w.x - 10, w.y - 10, w.w + 20, w.h + 20);
  const fair = weather === "sun" || weather === "clear";
  if (night) {
    for (let i = 0; i < 16; i++) {
      const x = w.x + 10 + ((i * 53) % 120), y = w.y + 14 + ((i * 97) % 250);
      c.fillStyle = `rgba(255,255,255,${0.35 + 0.65 * Math.abs(Math.sin(time * 1.3 + i))})`;
      c.beginPath();
      c.arc(x + 1.3, y + 1.3, 1.3, 0, Math.PI * 2);
      c.fill();
    }
    if (fair) {
      c.fillStyle = "#F5F1DC";
      c.beginPath();
      c.arc(115, 145, 17, 0, Math.PI * 2);
      c.fill();
    }
  } else if (fair) {
    c.fillStyle = rgba("#FFD66B", 0.25 + 0.1 * Math.sin(time * 1.2));
    c.beginPath();
    c.arc(110, 150, 38, 0, Math.PI * 2);
    c.fill();
    c.fillStyle = "#FFD66B";
    c.beginPath();
    c.arc(110, 150, 22, 0, Math.PI * 2);
    c.fill();
  }
  if (!fair) {
    const tone = weather === "storm" ? "#59617A" : night ? "#3A4566" : "#EEF2F8";
    // Three clouds at their own height, size and speed, crossing the glass.
    for (const [y, size, speed, phase] of [[150, 1, 7, 0], [236, 0.75, 4.5, 120], [310, 0.9, 5.5, 60]]) {
      const span = w.w + 160;
      cloud(c, w.x - 110 + ((time * speed + phase) % span), y, size, tone);
    }
  }
  if (weather === "rain" || weather === "storm") {
    // Drops at random places, speeds and lengths, falling with the wind.
    const count = weather === "storm" ? 46 : 32;
    c.lineWidth = 1.6;
    c.lineCap = "round";
    for (let i = 0; i < count; i++) {
      const seed = i * 12.9898;
      const r1 = Math.abs(Math.sin(seed) * 43758.5453) % 1;
      const r2 = Math.abs(Math.sin(seed * 1.7) * 24634.6345) % 1;
      const length = 9 + r1 * 9;
      const fall = (time * (360 + r2 * 220) + r2 * 900) % (w.h + 40);
      const x = w.x + r1 * (w.w + 30) - fall * 0.12;
      const y = w.y - 20 + fall;
      c.strokeStyle = rgba("#C7DBFF", 0.35 + r2 * 0.4);
      c.beginPath();
      c.moveTo(x, y);
      c.lineTo(x - length * 0.25, y + length);
      c.stroke();
    }
  }
  if (weather === "storm" && time % 5 < 0.12) {
    c.fillStyle = "rgba(255,255,255,0.55)";
    c.fillRect(w.x - 10, w.y - 10, w.w + 20, w.h + 20);
  }
}

/** A soft cloud: a flat base and three puffs, lighter on top. */
function cloud(c: CanvasRenderingContext2D, x: number, y: number, k: number, color: string) {
  const grad = c.createLinearGradient(0, y - 46 * k, 0, y + 12 * k);
  grad.addColorStop(0, rgba(color, 1));
  grad.addColorStop(1, rgba(color, 0.78));
  c.fillStyle = grad;
  c.beginPath();
  c.roundRect(x, y - 14 * k, 96 * k, 26 * k, 13 * k);
  c.moveTo(x + 48 * k, y - 15 * k);
  c.arc(x + 29 * k, y - 15 * k, 19 * k, 0, Math.PI * 2);
  c.moveTo(x + 80 * k, y - 24 * k);
  c.arc(x + 58 * k, y - 24 * k, 22 * k, 0, Math.PI * 2);
  c.moveTo(x + 92 * k, y - 16 * k);
  c.arc(x + 78 * k, y - 16 * k, 14 * k, 0, Math.PI * 2);
  c.fill("nonzero");
}

/** Code typing in while an agent works; a cursor blinking otherwise. */
function paintScreen(c: CanvasRenderingContext2D, time: number, busy: boolean) {
  const r = SCREEN;
  c.save();
  c.beginPath();
  c.rect(r.x, r.y, r.w, r.h);
  c.clip();
  c.fillStyle = "#0C1226";
  c.fillRect(r.x, r.y, r.w, r.h);
  if (busy) {
    const colors = ["#A78BFA", "#5AA8FF", "#34D399", "#FB923C"];
    const step = time / 0.22;
    const first = Math.floor(step);
    const typed = step - first;
    for (let i = 0; i < 7; i++) {
      const line = first + i;
      const width = 20 + ((line * 37) % 72);
      const indent = ((line * 13) % 3) * 10;
      c.fillStyle = rgba(colors[line % colors.length], 0.9);
      c.beginPath();
      c.roundRect(r.x + 8 + indent, r.y + 7 + i * 11, i === 6 ? width * typed : width, 4, 2);
      c.fill();
    }
    c.fillStyle = rgba("#8C73F2", 0.06);
    c.fillRect(r.x, r.y, r.w, r.h);
  } else if (Math.floor(time * 1.6) % 2 === 0) {
    c.fillStyle = rgba("#5AA8FF", 0.8);
    c.fillRect(r.x + 10, r.y + 10, 7, 10);
  }
  c.restore();
}

/** The real time, with a second hand that ticks. */
function paintClock(c: CanvasRenderingContext2D, now: Date) {
  const seconds = now.getSeconds() + now.getMilliseconds() / 1000;
  const minutes = now.getMinutes() + seconds / 60;
  const hours = (now.getHours() % 12) + minutes / 60;
  const ink = "#2B2236";
  hand(c, hours / 12, 24, 5, ink);
  hand(c, minutes / 60, 34, 4, ink);
  hand(c, Math.floor(seconds) / 60, 38, 1.6, "#FB923C");
  c.fillStyle = ink;
  c.beginPath();
  c.arc(CLOCK.x, CLOCK.y, 4, 0, Math.PI * 2);
  c.fill();
}

function hand(c: CanvasRenderingContext2D, turn: number, length: number, width: number, color: string) {
  const a = turn * 2 * Math.PI;
  c.strokeStyle = color;
  c.lineWidth = width;
  c.lineCap = "round";
  c.beginPath();
  c.moveTo(CLOCK.x, CLOCK.y);
  c.lineTo(CLOCK.x + Math.sin(a) * length, CLOCK.y - Math.cos(a) * length);
  c.stroke();
}

/** The streak plant, swaying a little in its pot. */
function paintPlant(c: CanvasRenderingContext2D, time: number, stage: Plant) {
  c.save();
  c.translate(POT.x, POT.y);
  c.rotate(Math.sin(time * 1.1) * 0.05);
  const dark = "#2FB86C", light = "#3DDC84";
  if (stage === "seed") {
    c.fillStyle = "#C9A27A";
    c.beginPath();
    c.ellipse(0, -2, 4, 3, 0, 0, Math.PI * 2);
    c.fill();
  } else if (stage === "sprout") {
    stem(c, 18, dark);
    leaf(c, 0, -16, -0.9, 0.7, light);
    leaf(c, 0, -16, 0.9, 0.7, dark);
  } else {
    stem(c, 50, dark);
    leaf(c, -1, -18, -0.95, 1, light);
    leaf(c, 1, -30, 0.85, 1, dark);
    leaf(c, 0, -42, -0.6, 0.85, light);
    if (stage === "bloom") {
      c.fillStyle = "#F472B6";
      for (let k = 0; k < 5; k++) {
        const a = (k / 5) * 2 * Math.PI;
        c.beginPath();
        c.arc(Math.cos(a) * 6, -58 + Math.sin(a) * 6, 5, 0, Math.PI * 2);
        c.fill();
      }
      c.fillStyle = "#FFD66B";
      c.beginPath();
      c.arc(0, -58, 4, 0, Math.PI * 2);
      c.fill();
    }
  }
  c.restore();
}

function stem(c: CanvasRenderingContext2D, height: number, color: string) {
  c.strokeStyle = color;
  c.lineWidth = 4;
  c.lineCap = "round";
  c.beginPath();
  c.moveTo(0, 0);
  c.quadraticCurveTo(3, -height / 2, 0, -height);
  c.stroke();
}

function leaf(c: CanvasRenderingContext2D, x: number, y: number, angle: number, size: number, color: string) {
  c.save();
  c.translate(x, y);
  c.rotate(angle);
  c.fillStyle = color;
  c.beginPath();
  c.ellipse(0, -9 * size, 6 * size, 11 * size, 0, 0, Math.PI * 2);
  c.fill();
  c.restore();
}

/** Someone is at the door: warm light around it, breathing. */
function paintDoor(c: CanvasRenderingContext2D, time: number, lit: boolean) {
  if (!lit) return;
  const d = DOOR;
  const a = 0.42 + 0.22 * Math.sin(time * 3);
  c.save();
  c.globalCompositeOperation = "lighter";
  const glow = c.createRadialGradient(d.x + d.w / 2, d.y + d.h / 2, 40, d.x + d.w / 2, d.y + d.h / 2, 300);
  glow.addColorStop(0, rgba("#FFBE5A", a));
  glow.addColorStop(1, "rgba(0,0,0,0)");
  c.fillStyle = glow;
  c.fillRect(d.x - 220, d.y - 60, d.w + 440, d.h + 120);
  // The light under the door
  c.fillStyle = rgba("#FFCF7A", a + 0.2);
  c.fillRect(d.x + 8, d.y + d.h - 6, d.w - 16, 6);
  c.restore();
}

/** Day: the window lights the room a little. Night: the room is dimmer, the lamp warmer. */
function paintLight(c: CanvasRenderingContext2D, night: boolean) {
  c.save();
  if (night) {
    c.fillStyle = "rgba(0,0,0,0.14)";
    c.fillRect(0, 0, ART.w, ART.h);
  }
  c.globalCompositeOperation = "lighter";
  const [x, y, r0, r1, color, alpha] = night ? [905, 330, 10, 260, "#FFB45A", 0.16] as const : [120, 260, 20, 520, "#9CC8FF", 0.12] as const;
  const g = c.createRadialGradient(x, y, r0, x, y, r1);
  g.addColorStop(0, rgba(color, alpha));
  g.addColorStop(1, "rgba(0,0,0,0)");
  c.fillStyle = g;
  c.fillRect(0, 0, ART.w, ART.h);
  c.restore();
}
