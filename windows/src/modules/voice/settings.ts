// The Voz section of the settings window (rendered only while the module is on).
// Speech models are downloaded only on a click; the microphone opens only on the hotkey. Everything runs on this PC.

import { onEvent } from "../../kit/tauri";
import { VoiceBridge } from "./bridge";
import type { SettingsUi } from "../../core/moduleApi";
import type { ModuleSettings } from "../../core/moduleSettings";
import { h } from "../../kit/dom";

/** Pinned downloads, shown before the click (the same values Rust verifies, engine.rs). */
const FILES = [
  { host: "github.com", what: "sherpa-onnx v2.0.3 (Windows x64; ficam só o programa de transcrição, o de vozes e o onnxruntime)", size: "26 MB", sha: "88adaac47d3b3fe5b341634fd17f8287340d1b99e23ba1b5a57ffc0a2a38d0bc" },
  { host: "huggingface.co", what: "Parakeet TDT 0.6B v3 int8 (4 arquivos)", size: "670 MB", sha: "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247 (encoder)" },
  { host: "huggingface.co", what: "separação de vozes do Notetaker (pyannote + 3D-Speaker)", size: "30 MB", sha: "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2 (embedding)" },
];

const toggle = (on: boolean, label: string, change: (v: boolean) => void) => {
  const el = h("button", { class: on ? "switch on" : "switch", "aria-pressed": on, "aria-label": label });
  el.addEventListener("click", () => { on = !on; el.classList.toggle("on", on); el.setAttribute("aria-pressed", String(on)); change(on); });
  return el;
};

/** Rust keeps these keys in `extra`: absent = the default (settingsDefaults), "" = off. */
export function voiceSettingsSection(ms: ModuleSettings, ui: SettingsUi): { el: HTMLElement; dispose(): void } {
  const cur = () => ms.get<{ voiceHotkey: string; voiceFlowEnabled: boolean; voiceAssistHotkey: string; voiceSpeak: boolean; voiceHush: boolean }>();
  const status = h("span", { class: "hint" });
  const err = h("div", { class: "notice warn", style: "display:none" });
  const dl = h("button", { class: "btn secondary", text: "Baixar Parakeet" }) as HTMLButtonElement;
  const showError = (msg: string) => {
    err.style.display = msg ? "" : "none";
    err.textContent = msg;
  };
  const files = h("div", { class: "hint", style: "display:block;margin-top:4px;user-select:text" },
    ...FILES.map((f) => h("div", { text: `${f.host}: ${f.what}, ${f.size}, SHA-256 ${f.sha}` })));

  const refresh = async () => {
    const st = await VoiceBridge.voiceModelStatus();
    status.textContent = st?.ready ? (st.diarizerReady ? "Instalado." : "Instalado (sem a separação de vozes: baixe de novo).") : "Não instalado.";
    dl.textContent = `Baixar Parakeet (~${st?.downloadMb ?? 730} MB)`;
    dl.disabled = !!st?.ready && !!st?.diarizerReady;
    showError(st?.hotkeyError ?? "");
  };
  dl.addEventListener("click", async () => {
    dl.disabled = true;
    status.textContent = "Baixando…";
    try {
      await VoiceBridge.voiceDownloadModel();
    } catch (e) {
      status.textContent = String(e).replace(/^Error:\s*/, "");
      dl.disabled = false;
      return;
    }
    void refresh();
  });

  const flow = toggle(cur().voiceFlowEnabled === true, "Ditado em qualquer app (Ctrl direito)", (v) => void ms.save({ voiceFlowEnabled: v }));
  const hush = toggle(cur().voiceHush !== false, "Silenciar outros apps enquanto fala", (v) => void ms.save({ voiceHush: v }));

  const assist = h("input", {
    type: "text", value: cur().voiceAssistHotkey, spellcheck: "false", placeholder: "ex.: Ctrl+Alt+Space (vazio = desligado)",
  }) as HTMLInputElement;
  assist.addEventListener("change", () => {
    void ms.save({ voiceAssistHotkey: assist.value.trim() }).then(() => ui.timeout(() => void refresh(), 300));
  });
  const speak = toggle(cur().voiceSpeak === true, "Falar a confirmação", (v) => void ms.save({ voiceSpeak: v }));

  const input = h("input", {
    type: "text", value: cur().voiceHotkey, spellcheck: "false", placeholder: "ex.: Ctrl+Alt+V",
  }) as HTMLInputElement;
  input.addEventListener("change", () => {
    // Rust tries the new combo on save; the verdict comes back as `hotkey-error`.
    void ms.save({ voiceHotkey: input.value.trim() }).then(() => ui.timeout(() => void refresh(), 300));
  });

  const offs = [
    onEvent<{ file: string; received: number; total: number }>("voice-download", (p) => {
      status.textContent = `Baixando ${p.file}… ${p.total ? Math.round((100 * p.received) / p.total) + "%" : ""}`;
    }),
    onEvent<{ name: string; error: string }>("hotkey-error", (p) => { if (p.name === "voice") showError(p.error); }),
  ];
  void refresh();
  const el = h("section", { id: "voice" },
    h("h2", {}, h("span", { text: "Voz" })),
    h("div", { class: "row" },
      h("label", { text: "Atalho de voz" }),
      input,
      h("span", { class: "hint", text: "Tudo roda neste computador: a única conexão é o download que você clica, de github.com e huggingface.co. O microfone só abre quando você aperta o atalho. Ex.: Ctrl+Alt+V. Aperte de novo (ou Enter) para finalizar; Esc cancela. Vazio = sem atalho." }),
    ),
    h("div", { class: "row" }, h("label", { text: "Parakeet" }), dl, status, files,
      h("span", { class: "hint", text: "Transcreve em 25 idiomas (português incluído) e descobre sozinho qual está sendo falado. Roda só durante a transcrição e sai da memória em seguida." })),
    h("div", { class: "row" }, h("label", { text: "Silenciar outros apps" }), hush,
      h("span", { class: "hint", text: "Enquanto o microfone está aberto, vídeos, música e chamadas ficam mudos no mixer do Windows e voltam quando ele fecha. Apps que você mesmo silenciou continuam como estavam." })),
    h("div", { class: "row" },
      h("label", { text: "Ditado em qualquer app (Ctrl direito)" }),
      flow,
      h("span", { class: "hint", text: "Segure o Ctrl direito e fale; solte para colar o texto no app em foco. Dois toques rápidos = mãos livres; um toque encerra; Esc cancela. Usa um gancho de teclado do Windows; nenhuma tecla é gravada; o texto é colado no app em foco e a área de transferência é restaurada; apps rodando como administrador não recebem a colagem." }),
    ),
    h("div", { class: "row" },
      h("label", { text: "Atalho do assistente" }),
      assist,
      h("span", { class: "hint", text: "Diga o nome de um comando do Coucou (ex.: \"próxima faixa\") e ele é executado. Sem correspondência, o pedido vai para o Claude Code em segundo plano (sem janela): ele usa só as ferramentas liberadas nas suas permissões do Claude, mais abrir apps, e a resposta aparece na ilha. Não há palavra de ativação: o microfone só abre no atalho." }),
    ),
    h("div", { class: "row" }, h("label", { text: "Falar a confirmação" }), speak, h("span", { class: "hint", text: "Lê em voz alta \"Feito: …\" com a voz padrão do Windows, depois de um comando do assistente." })),
    err,
  );
  return { el, dispose: () => offs.forEach((o) => void o.then((off) => off())) };
}

export const settingsSections = { voice: voiceSettingsSection };
