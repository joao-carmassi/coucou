// Voice input: a global hotkey toggles the microphone, the recording is transcribed on the device by Parakeet
// (engine.rs) and shown on a card; "Enviar" (in the UI) launches a Claude session with it. Also home to the
// Notetaker's recording and processing (notes.rs): the `notes` module is TS-only and needs this one.

pub mod agent;
pub mod cfg;
pub mod engine;
pub mod flow;
pub mod hush;
pub mod notes;
pub mod voice;

use tauri::AppHandle;

use crate::core::host::{Module, ModuleCtx};
use crate::core::hotkeys;
use crate::core::settings::Settings;

pub struct Voice;

impl Module for Voice {
    fn id(&self) -> &'static str {
        "voice"
    }

    fn start(&self, ctx: &ModuleCtx, s: &Settings) {
        hush::restore_left_over();
        voice::configure(s);
        set_hotkey(&ctx.app, s);
        flow::set(ctx, cfg::flow_enabled(s));
    }

    fn migrate(&self, s: &mut Settings) -> bool {
        cfg::migrate(s)
    }

    fn on_save(&self, _current: &Settings, incoming: &mut Settings) {
        cfg::mirror_legacy(incoming);
    }

    fn apply(&self, ctx: &ModuleCtx, s: &Settings) {
        voice::configure(s);
        set_hotkey(&ctx.app, s);
        flow::set(ctx, cfg::flow_enabled(s));
    }

    fn stop(&self, ctx: &ModuleCtx) {
        hotkeys::clear(&ctx.app, "voice");
        hotkeys::clear(&ctx.app, "voice-assist");
        hotkeys::clear(&ctx.app, "notes");
        flow::set(ctx, false); // removes the keyboard hook
        voice::stop(); // the capture loop ends within 30 ms and closes the microphone
        notes::stop(); // a call being recorded keeps its audio for "Tentar de novo"
    }
}

fn set_hotkey(app: &AppHandle, s: &Settings) {
    let combo = hotkeys::clean(&cfg::hotkey(s), cfg::DEFAULT_HOTKEY);
    hotkeys::set(app, "voice", "Voz", &combo, voice::on_hotkey);
    // "" = the assistant is off (no default combo). An invalid combo is dropped, not replaced.
    let assist = hotkeys::clean(&cfg::assist_hotkey(s), "");
    hotkeys::set(app, "voice-assist", "Assistente de voz", &assist, voice::on_assist_hotkey);
    // The Notetaker's hotkey exists only while its module is on.
    let notes = if s.module_on("notes", false) { hotkeys::clean(&cfg::notes_hotkey(s), "") } else { String::new() };
    hotkeys::set(app, "notes", "Notetaker", &notes, notes::on_hotkey);
}

pub const PREFIXES: &[&str] = &["voice_", "notes_"];

pub fn modules() -> Vec<Box<dyn Module>> {
    vec![Box::new(Voice)]
}

pub fn handler() -> crate::core::host::Handler {
    use agent::*;
    use notes::*;
    use voice::*;
    crate::core::host::handler(tauri::generate_handler![
        voice_start, voice_stop, voice_cancel, voice_model_status, voice_download_model, voice_speak, voice_agent,
        notes_start, notes_stop, notes_list, notes_open, notes_folder_open, notes_retry
    ])
}
