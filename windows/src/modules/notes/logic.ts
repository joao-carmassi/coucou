// Pure helpers of the Notetaker's tab (no DOM), so Node tests can load them.
import type { NoteRow } from "./bridge";

/** 65 s → "1:05", 3725 s → "1:02:05". */
export function elapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const mm = String(Math.floor(s / 60) % 60).padStart(2, "0");
  const ss = String(s % 60).padStart(2, "0");
  return s >= 3600 ? `${Math.floor(s / 3600)}:${mm}:${ss}` : `${Math.floor(s / 60)}:${ss}`;
}

/** What a row says on its right side. */
export function rowStatus(n: Pick<NoteRow, "status" | "start" | "end" | "todos">): string {
  switch (n.status) {
    case "recording": return "gravando";
    case "processing": return "processando…";
    case "failed": return "falhou";
    default: {
      const len = n.end ? elapsed(n.end - n.start) : "";
      const todos = n.todos ? ` · ${n.todos} ${n.todos === 1 ? "tarefa" : "tarefas"}` : "";
      return `${len}${todos}`;
    }
  }
}
