// Voice module: hotkey (Rust) -> listening (until Enter/hotkey; Esc cancels) -> transcript -> transcript inline on the voice card -> Enter launches a
// Claude session with the text. Without the claude module the card offers "Copiar" instead.

import type { Disposer, IslandApi, ModuleDef } from "../../core/moduleApi";
import { App } from "../../kit/app";
import { VoiceBridge } from "./bridge";
import { bindFlow, FLOW_STATUS } from "./flow";
import { match } from "./logic";
import { buildVoiceView, send, Voice } from "./view";

const reviewing = () => Voice.phase === "review";
const STATUS: Partial<Record<string, string>> = { listening: "ouvindo…", transcribing: "transcrevendo…", review: "voz: revisar" };

function start(api: IslandApi): Disposer {
  // No reset here: the view is built before start() and already writes Voice.level; stop resets.
  const line = () => {
    const text = STATUS[Voice.phase] ?? FLOW_STATUS[Voice.flow];
    api.status.set(text ? { priority: 40, text } : null);
  };
  // One pinned request while the card is up, in every phase (listening, transcribing, review, error). Below another
  // module's request (a Claude approval) it queues: the phase is set, the card does not take the screen over.
  let asked: Disposer | null = null;
  const release = () => { asked?.(); asked = null; };
  const show = () => {
    const prev = asked;
    asked = api.island.request({ view: "voice", priority: 40, pin: true });
    prev?.();
  };
  // Enter/Esc are captured only while listening or while a transcript is on the card: the listener exists
  // only then (never while parked/hidden) and the window takes focus (App.focusWindow) so the keys reach it while the user typed elsewhere.
  let offKeys: Disposer | null = null;
  const keys = (on: boolean) => {
    if (on === !!offKeys) return;
    void App.focusWindow(on);
    if (!on) { offKeys?.(); offKeys = null; return; }
    const onKey = (e: KeyboardEvent) => {
      if (e.repeat || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
      if (api.island.view() !== "voice") return; // a request card in front owns the keys
      const listening = Voice.phase === "listening";
      if (!listening && !reviewing()) return;
      if (e.key === "Enter") { e.preventDefault(); if (listening) void VoiceBridge.voiceStop(); else void send(api); }
      else if (e.key === "Escape") {
        e.preventDefault();
        if (listening) void VoiceBridge.voiceCancel();
        Voice.phase = "none";
        Voice.leave();
      }
    };
    window.addEventListener("keydown", onKey);
    offKeys = () => window.removeEventListener("keydown", onKey);
  };
  Voice.leave = () => {
    api.avatar.level(0);
    keys(false);
    release();
    line();
    // Another module's request now in front keeps the island; otherwise fold it.
    if (!api.island.busy()) api.island.close();
  };
  // "Aguardar": hide the island, keep the transcript. No timer is left behind; the keys are released
  // (onVisibility) and come back when the island opens on the card again.
  Voice.park = () => { keys(false); api.island.close(); };
  const offs: Disposer[] = [
    api.onVisibility((mode) => {
      if (!reviewing()) return;
      keys(mode === "expanded");
    }),
    // Hotkey while not recording: bring a waiting transcript back, else start listening.
    api.listen("voice-hotkey", () => {
      if (reviewing()) { keys(false); show(); keys(true); return; }
      VoiceBridge.voiceStart().catch((e) => { Voice.phase = "error"; Voice.note = String(e).replace(/^Error:\s*/, ""); line(); show(); });
    }),
    api.listen<{ state: string; message: string }>("voice-state", ({ state, message }) => {
      if (state === "listening") Voice.phase = "listening";
      else if (state === "transcribing") Voice.phase = "transcribing";
      else if (state === "error") { Voice.phase = "error"; Voice.note = message; }
      else {
        // idle: nothing was heard closes the card; a transcript waiting for a click stays.
        if (Voice.phase === "listening" || Voice.phase === "transcribing") {
          Voice.phase = "none";
          release();
          line();
          if (api.island.view() === "voice") api.island.close();
        }
        return;
      }
      keys(state === "listening");
      line();
      show();
    }),
    api.listen<number>("voice-level", (v) => {
      if (Voice.phase !== "listening" && Voice.flow !== "listening") return;
      api.avatar.level(v);
      if (Voice.phase === "listening" && Voice.level)Voice.level.style.width = `${Math.round(v * 100)}%`;
    }),
    // Assistant hotkey (off while empty): same card as a take, but the text is matched against the registered actions.
    api.listen("voice-assist-hotkey", () => {
      VoiceBridge.voiceStart("assist").catch((e) => { Voice.phase = "error"; Voice.note = String(e).replace(/^Error:\s*/, ""); line(); show(); });
    }),
    api.listen<{ text: string; mode?: string }>("voice-text", ({ text, mode }) => {
      if (mode === "assist") {
        // Only a registered action runs (api.actions.run); nothing else is ever launched. No match: the text waits for a click.
        const hit = match(text, api.actions.all());
        if (hit && api.actions.run(hit.key)) {
          Voice.phase = "none";
          Voice.leave();
          const done = `Feito: ${hit.title}`;
          api.island.notice({ text: done, key: "assist", peek: true });
          if (api.settings<{ voiceSpeak: boolean }>().voiceSpeak === true) void VoiceBridge.voiceSpeak(done);
          return;
        }
        // No match: Claude Code does it in the background (agent.rs); the answer comes back as "voice-agent".
        Voice.phase = "none";
        Voice.leave();
        VoiceBridge.voiceAgent(text).then(
          () => api.island.notice({ text: `Claude: ${text}`, key: "assist", peek: true, ms: 6000 }),
          (e) => api.island.notice({ text: String(e).replace(/^Error:\s*/, ""), key: "assist", peek: true }),
        );
        return;
      }
      Voice.text = text;
      Voice.phase = "review";
      keys(true);
      line();
      show();
    }),
    api.listen<{ ok: boolean; text: string }>("voice-agent", ({ text }) => {
      api.island.notice({ text, key: "assist", peek: true, ms: 10000 });
      if (api.settings<{ voiceSpeak: boolean }>().voiceSpeak === true) void VoiceBridge.voiceSpeak(text);
    }),
    // Flow: only while its setting is on. A failed take shows its reason on the card.
    bindFlow(api, { line, error: (m) => { Voice.phase = "error"; Voice.note = m; line(); show(); } }),
    // The transcript stays reachable (a close or a hover does not lose it) until Enter/Esc: its request stays in the core queue.
  ];
  return () => {
    keys(false);
    for (const off of offs.reverse()) off();
    api.status.set(null);
    Voice.reset();
  };
}

export const voiceModule: ModuleDef = {
  id: "voice",
  views: [{
    name: "voice",
    layout: { height: 160, botX: 60, botY: null, botDiameter: 50 },
    build: buildVoiceView,
  }],
  start,
};
