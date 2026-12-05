// The Notetaker (TS side; the recording and processing are Rust, in the voice module): the Notas tab, a status
// line while a call is recorded, and a notice when its note is ready. Needs the voice module (manifest `requires`).
import { BAND, PANEL_H, type Disposer, type IslandApi, type ModuleDef } from "../../core/moduleApi";
import { svg } from "../../kit/dom";
import { ICONS } from "../../kit/icons";
import { NotesBridge, type NoteState } from "./bridge";
import { elapsed } from "./logic";
import { buildNotesView, Notes } from "./view";

function start(api: IslandApi): Disposer {
  let tick: Disposer | null = null;
  const line = () => api.status.set(Notes.live ? { priority: BAND.AMBIENT, text: `● gravando ${elapsed(Date.now() - Notes.live.start)}` } : null);
  const refresh = async () => {
    Notes.rows = (await NotesBridge.list()) ?? [];
    const rec = Notes.rows.find((n) => n.status === "recording");
    Notes.live = rec ? { id: rec.id, start: rec.start } : null;
    sync();
  };
  // The seconds count only while recording and while someone can see them.
  const sync = () => {
    if (Notes.live && !tick) tick = api.interval(() => { line(); Notes.redraw(); }, 1000, { whenVisible: true });
    if (!Notes.live && tick) { tick(); tick = null; }
    line();
    Notes.redraw();
    api.island.redraw();
  };
  const off = api.listen<NoteState>("notes-state", (s) => {
    if (s.status === "recording" && s.id && s.start) {
      Notes.live = { id: s.id, start: s.start };
      Notes.error = Notes.step = "";
    } else if (s.status === "processing") {
      Notes.live = null;
      Notes.step = s.step ?? "Processando…";
    } else if (s.status === "ready") {
      Notes.step = "";
      api.island.notice({ text: "Nota da chamada pronta", key: "notes", peek: true });
    } else if (s.status === "failed") {
      Notes.live = null;
      Notes.step = "";
      Notes.error = s.error ?? "Falhou.";
    }
    sync();
    if (s.status !== "processing") void refresh();
  });
  void refresh();
  return () => {
    off();
    tick?.();
    api.status.set(null);
    Notes.reset();
  };
}

export const notes: ModuleDef = {
  id: "notes",
  views: [{ name: "notes", layout: { height: PANEL_H, botX: 67, botY: 108, botDiameter: 71 }, build: buildNotesView }],
  tabs: [{ view: "notes", title: "Notas", icon: () => svg(ICONS.doc, 13), order: 45 }],
  start,
};
