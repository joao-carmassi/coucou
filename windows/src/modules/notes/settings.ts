// The Notetaker section of the settings window (rendered only while the module is on). Must not import index.ts.
import type { SettingsUi } from "../../core/moduleApi";
import type { ModuleSettings } from "../../core/moduleSettings";
import { h } from "../../kit/dom";

function notesSettingsSection(ms: ModuleSettings, _ui: SettingsUi): { el: HTMLElement } {
  const input = h("input", { type: "text", value: ms.get<{ notesHotkey: string }>().notesHotkey, spellcheck: "false", placeholder: "ex.: Ctrl+Alt+N (vazio = sem atalho)" }) as HTMLInputElement;
  input.addEventListener("change", () => void ms.save({ notesHotkey: input.value.trim() }));
  return {
    el: h("section", { id: "notes" },
      h("h2", {}, h("span", { text: "Notetaker" })),
      h("div", { class: "row" }, h("label", { text: "Atalho gravar/parar" }), input),
      h("div", { class: "hint", style: "display:block" },
        "Grava o seu microfone e o som do PC (nenhum bot entra na chamada: avise quem está nela). Ao parar, o Parakeet transcreve pessoa por pessoa neste PC e o seu Claude Code (claude -p) escreve título, resumo e tarefas. A nota vai para Documentos\Coucou\Notas em Markdown e o áudio é apagado. Use fone de ouvido: sem ele, a voz dos outros volta pelo microfone e sai também como \"Você\". Para sozinha após 15 min de silêncio ou 4 h."),
    ),
  };
}

export const settingsSections = { notes: notesSettingsSection };
