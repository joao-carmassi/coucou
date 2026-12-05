// The Notas tab: record / stop, what the processing is doing, and the last notes (a click opens the Markdown;
// a failed one with its audio kept is processed again). State lives here; index.ts feeds it from `notes-state`.
import { h, svg, clear } from "../../kit/dom";
import { ICONS } from "../../kit/icons";
import { paneHead, paneList, paneMain, paneSub, paneTab, panel } from "../../kit/panel";
import { empty, fileStatus, row } from "../../kit/list";
import type { ViewHost } from "../../core/moduleApi";
import { NotesBridge, type NoteRow } from "./bridge";
import { elapsed, rowStatus } from "./logic";

export const Notes = {
  rows: [] as NoteRow[],
  /** The call being recorded (its start, ms). */
  live: null as { id: string; start: number } | null,
  /** "Transcrevendo 42 trechos…" while a note is processed. */
  step: "",
  error: "",
  redraw: () => {},
  reset() {
    this.rows = [];
    this.live = null;
    this.step = this.error = "";
    this.redraw = () => {};
  },
};

const fail = (e: unknown) => {
  Notes.error = String(e).replace(/^Error:\s*/, "");
  Notes.redraw();
};

export function buildNotesView(): ViewHost {
  const sub = paneSub();
  const rec = h("button", { class: "btn primary" }) as HTMLButtonElement;
  const folder = h("button", { class: "btn secondary", text: "Abrir pasta", onclick: () => void NotesBridge.openFolder() });
  const note = h("div", { class: "hint", style: "padding:2px 13px 6px" }); // 13 px: the inset of the tab title and the rows
  const head = paneHead(paneTab(h("b", { text: "Notas" })), h("div", { class: "grow" }), sub);
  const list = paneList();
  const main = paneMain(head, h("div", { style: "display:flex;gap:8px;align-items:center;padding:8px 13px 4px" }, rec, folder), note, list);
  const el = panel({ main, side: { title: "Notetaker", sub: "chamadas" } });

  rec.addEventListener("click", () => {
    Notes.error = "";
    if (Notes.live) void NotesBridge.stop();
    else NotesBridge.start().catch(fail);
  });

  const draw = () => {
    const live = Notes.live;
    // A drawn mark, not a glyph: "●" / "■" sit on the text baseline, below the button's centre.
    const mark = h("i", { style: `display:inline-block;width:8px;height:8px;background:#F4505E;border-radius:${live ? 2 : 4}px` });
    rec.replaceChildren(mark, h("span", { text: live ? `Parar · ${elapsed(Date.now() - live.start)}` : "Gravar chamada" }));
    sub.textContent = live ? "gravando microfone + som do PC" : "";
    note.textContent = Notes.error || Notes.step;
    note.style.color = Notes.error ? "#F4505E" : "";
    clear(list);
    for (const n of Notes.rows.slice(0, 6)) {
      const when = new Date(n.start).toLocaleString("pt-BR", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
      const status = fileStatus(rowStatus(n));
      if (n.status === "failed") status.style.color = "#F4505E";
      const onclick = () => {
        if (n.status === "ready" && n.hasMarkdown) NotesBridge.open(n.id).catch(fail);
        else if (n.status === "failed") NotesBridge.retry(n.id).then(() => { Notes.step = "Processando de novo…"; Notes.redraw(); }).catch(fail);
      };
      const title = n.status === "failed" ? `${n.error ?? "Falhou"} · clique para tentar de novo` : n.status === "ready" ? "Abrir a nota" : "";
      list.append(row({ icon: svg(ICONS.doc, 12), title: n.title, where: when, status, attrs: { onclick, title } }));
    }
    if (Notes.rows.length === 0) list.append(empty("Nenhuma chamada gravada ainda."));
  };
  return { el, sync: () => { Notes.redraw = draw; draw(); } };
}
