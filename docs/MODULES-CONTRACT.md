# Module contract (M4)

Authoritative spec for the module system. Written by the Opus advisor against `m3-ok`; adapted
to the **core-only** tree (tag `m3b-core-only`): there is no legacy code to adapt, modules are
ported one by one in M5 from `git show m3-ok:<path>`.

Decisions: modules ON by default: `board`, `claude`, `media`, `upload`. OFF: `timer`, `voice`, and the
seven service modules (`github`, `vercel`, `stripe`, `n8n`, `resend`, `calcom`, `notion`). `upload` requires `claude` (`voice` stopped requiring it in 0.13, see the last section). A disabled module has no tab, view,
pill, timer, thread, or listener. One status line: highest priority wins. Commands are NOT
gated in M4 (a command only answers a request); `host.require(id)` exists for M5.
Settings stay one FLAT `settings.json`; unknown keys travel in `extra`.

Rule for `compact.ts`, `avatar.ts`, `moduleApi.ts`, `modules/catalog.ts`: only `import type {...}`
(never `import { type X }`), so Node can load them in tests.

## Rust (M4a)

> Since 0.6.0 the registration lines shown below (`pub mod`, `registry()`, `handler!`) are generated: see "Rust modules are zero-edit". The host API itself is unchanged.

`core/host.rs` (new). Module trait, ModuleCtx, TaskSet, ModuleHost:

```rust
pub struct ModuleInfo { pub id: &'static str, pub label: &'static str, pub default_enabled: bool, pub requires: &'static [&'static str], pub group: Option<&'static str> }

pub trait Module: Send + Sync {
    fn id(&self) -> &'static str;
    /// Never called while the module is off. Must not call the host (its lock is held).
    fn start(&self, ctx: &ModuleCtx, s: &Settings);
    fn stop(&self, _ctx: &ModuleCtx) {}               // unblock what the host cannot end by itself
    fn apply(&self, _ctx: &ModuleCtx, _s: &Settings) {} // settings saved while running
}
enum Task { Thread(std::thread::JoinHandle<()>), Async(tauri::async_runtime::JoinHandle<()>) }
pub struct TaskSet(Mutex<Vec<Task>>);   // end(id): abort async; join threads within GRACE=250ms, log stuck ones
pub struct ModuleCtx { pub id, pub app: AppHandle, pub stop: Arc<AtomicBool>, pub tasks: TaskSet, listeners: Mutex<Vec<EventId>> }
impl ModuleCtx {
    pub fn stopping(&self) -> bool;
    pub fn spawn<F: FnOnce(Arc<AtomicBool>) + Send + 'static>(&self, f: F); // the ONLY way a module makes a thread
    pub fn spawn_async<F: Future<Output=()> + Send + 'static>(&self, f: F);
    pub fn adopt(&self, h: tauri::async_runtime::JoinHandle<()>);
    pub fn listen<F: Fn(tauri::Event) + Send + 'static>(&self, event: &str, f: F);
}
pub struct ModuleHost { catalog, modules: Vec<Box<dyn Module>>, running: Mutex<HashMap<&'static str, Arc<ModuleCtx>>>, effective: Mutex<BTreeMap<String,bool>> }
impl ModuleHost {
    pub fn new(catalog: &'static [ModuleInfo], modules: Vec<Box<dyn Module>>) -> Self;
    /// stored ?? default, and every requirement on.
    pub fn resolve(&self, s: &Settings) -> BTreeMap<String,bool>;
    /// Boot and every save: stop what went off (reverse order), start what came on, call apply on running, emit `modules-changed` if the map moved.
    pub fn sync(&self, app: &AppHandle, s: &Settings);
    pub fn set_enabled(&self, app: &AppHandle, id: &str, on: bool, s: &Settings); // logs "[module] start|stop <id>"; stop: set ctx.stop, m.stop(), unlisten all, tasks.end
    pub fn is_enabled(&self, id: &str) -> bool;
    pub fn require(&self, id: &str) -> Result<(), String>; // "O módulo {label} está desligado nas Configurações."
    pub fn state(&self) -> BTreeMap<String,bool>;
}
pub async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String>;
```

Unit test: `requires_follow_claude` (claude off => voice and upload off).

`modules/mod.rs`:

```rust
pub const CATALOG: &[ModuleInfo] = &[
  ModuleInfo { id: "claude", label: "Claude Code", default_enabled: true,  requires: &[], group: Some("Claude") },
  ModuleInfo { id: "media", label: "Mídia", default_enabled: true, requires: &[], group: None },
  ModuleInfo { id: "timer", label: "Timer", default_enabled: false, requires: &[], group: None },
  ModuleInfo { id: "upload", label: "Soltar arquivo", default_enabled: true, requires: &["claude"], group: Some("Claude") },
  ModuleInfo { id: "voice", label: "Voz", default_enabled: false, requires: &["claude"], group: Some("Claude") },
  ModuleInfo { id: "github", label: "GitHub", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "vercel", label: "Vercel", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "stripe", label: "Stripe", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "n8n", label: "n8n", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "resend", label: "Resend", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "calcom", label: "Cal.com", default_enabled: false, requires: &[], group: Some("Integrações") },
  ModuleInfo { id: "notion", label: "Notion", default_enabled: false, requires: &[], group: Some("Integrações") },
];
pub fn registry() -> Vec<Box<dyn Module>> { vec![] } // M5 adds one entry per ported module
```
(`timer` and `upload` may exist only in TS: catalog entry, no `impl Module`.)

`core/hotkeys.rs` (new): the `GetMessageW` loop, shared; module registers its own combo.
(Written in M4a as an empty-but-working API; first user is the voice/claude port in M5.)
```rust
pub type Handler = fn(&AppHandle);
pub fn set(app: &AppHandle, name: &'static str, label: &'static str, combo: &str, on: Handler); // "" clears; thread rebuilt only on change
pub fn clear(app: &AppHandle, name: &'static str);
pub fn error() -> String;
pub fn clean(s: &str, default: &str) -> String;
```
Source of the loop to adapt: `git show m3-ok:windows/src-tauri/src/modules/voice/voice.rs` (parse_hotkey, hotkey_loop, quit_thread, THREAD, HANDLE). Error event keeps the name `voice-hotkey-error`.

`core/settings.rs`:
- struct uses `#[serde(default, rename_all = "camelCase")]`; keep `extra` flatten.
- add `#[serde(default)] pub modules_enabled: BTreeMap<String,bool>` (before `extra`), and
  `pub fn module_on(&self, id:&str, default:bool)->bool`.
- `load()`: when parsing fails, copy the file to `settings.json.corrupt-<unix_secs>` (std::fs::copy, never overwrite the original), return defaults.
- migration (voice was `voiceEnabled`, integrations were `activeIntegrations`): since the module fields live in `extra` now, read them from `extra`:
```rust
/// Fills the switches a pre-module settings.json lacks; keys present are the user's. True when something was added.
pub fn migrate_modules(s: &mut Settings) -> bool; // claude/media/upload => true; timer => false; voice => extra["voiceEnabled"] truthy; one module per service (github, vercel, stripe, n8n, resend, calcom, notion) => true when extra["activeIntegrations"] contains `integration_<short>`, else false
```
Tests: keep `removed_keys_round_trip`; add `migrate_installed_baseline` (same sample JSON; expected map `{claude,media,upload:true; timer,voice,github,vercel,stripe,n8n,resend,calcom,notion:false}`; every original key still equal after serialize), `migrate_keeps_user_choice` (`{"timer":true,"claude":false}` stays), `migrate_from_legacy` (`voiceEnabled:true` -> voice on).

`lib.rs`: `.manage(ModuleHost::new(modules::CATALOG, modules::registry()))`; in `run()`: `let mut loaded = settings::load(); if settings::migrate_modules(&mut loaded) { let _ = settings::save(&loaded); }`; in setup after log line: `handle.state::<ModuleHost>().sync(&handle, &loaded);`. `BootInfo` gains `modules: BTreeMap<String,bool>` (= host.state()). `save_settings`: inside the lock `if settings.modules_enabled.is_empty() { settings.modules_enabled = current.modules_enabled.clone(); }`; AFTER releasing the lock call `app.state::<ModuleHost>().sync(&app, &settings)` (never under the Shared lock: deadlock risk). Commands stay the 13 core ones (the 13th, `inbox_ingest`, lives in `core/inbox.rs`).

## TypeScript (M4b)

`core/moduleApi.ts` (types only + `resolveEnabled`):

```ts
import type { BotEmoteName, BotStateName, IslandMode, ViewLayout } from "./layout";
import type { Settings } from "./state";
import type { FsmState } from "../island/fsm";
import type { ViewActions } from "../views/views";
export type Disposer = () => void;
/** Higher wins, tie goes to the most recent. Optional neutral bands: BAND = { URGENT: 90, NOTICE: 60, PINNED: 35, ACTIVE: 30, AMBIENT: 10 }. */
export interface StatusLine { priority: number; text: string; icon?: string; ttlMs?: number; urgent?: boolean;
  /** Shown beside other pills in place of the mini grid (the timer). Default: only when no other pill. */ overGrid?: boolean }
export interface AvatarSignal { state: BotStateName; priority: number; emote?: BotEmoteName; ttlMs?: number }
export interface ViewHost { el: HTMLElement; sync(): void; focus?(): void; tick?(nowMs: number): void; readonly height?: number }
export interface ViewContext { actions: ViewActions; onResize(): void; api: IslandApi }
export interface ViewDef { name: string; layout: ViewLayout; tabOf?: string; lightsHome?: true; keyboard?: boolean; build(ctx: ViewContext): ViewHost }
export interface TabDef { view: string; title: string; icon(): Element; order: number; home?: true }
export interface Overlay { el: HTMLElement; active(): boolean; frame(nowMs: number): boolean; cursor?(x:number,y:number):void; place?(islandW:number):void; leaving?(nextView:string):void }
export interface HomeRequest { view: string; priority: number }
export interface IslandHooks { homeView(): HomeRequest | null; keepAwake(): boolean; pillOpen(taskId: string): boolean; avatarClick(): boolean; avatarPull(): void }
export interface IslandHost { // what Island lends the registry
  readonly actions: ViewActions; open(view: string): void; addRequest(owner: string, spec: RequestSpec): Disposer; hide(): void; collapse(): void; reveal(): void;
  setView(view: string): void; note(text: string): void; error(err: unknown): void; mouseInside(): boolean;
  fsmState(): FsmState; layoutHint(): void; redraw(): void; // host side only; modules get api.island.redraw
  addView(def: ViewDef, ctx: ViewContext): Disposer; setTabs(tabs: TabDef[]): void; addOverlay(o: Overlay): Disposer; addHistory(view: string, def: HistoryDef): { push(): void; off: Disposer };
  avatarEmote(e: BotEmoteName): void; avatarMorph(v: number): void; avatarGulp(): void }
export interface IslandApi {
  readonly id: string; settings(): Settings;
  listen<T>(event: string, fn: (payload: T) => void): Disposer;
  timeout(fn: () => void, ms: number): Disposer;
  interval(fn: () => void, ms: number, opts?: { whenVisible?: boolean }): Disposer;
  status: { set(line: StatusLine | null): void; source(key: string, def: { label: string; view?: string }): { set(line: StatusLine | null): void; dispose(): void }; pinned(key: string): boolean; anyPinned(): boolean; pin(key: string, on: boolean): void };
  avatar: { publish(sig: AvatarSignal | null): void; emote(e: BotEmoteName): void; morph(v: number): void; gulp(): void };
  island: { open(view: string): void; request(spec: { view: string; priority: number; pin?: boolean; ms?: number }): Disposer; busy(): boolean; setView(view: string): void; close(): void; wake(): void; hide(): void;
    keepAwake(pred: () => boolean): Disposer; mode(): IslandMode; fsmState(): FsmState; mouseInside(): boolean; view(): string;
    note(text: string): void; error(err: unknown): void; overlay(o: Overlay): Disposer;
    history(view: string, def: { current(): unknown; restore(state: unknown, dir: "back" | "forward"): void }): () => void; // joins the view's own screens to the mouse back/forward history; call the returned push() after a user navigation
    /* + onChange/home/mouse/mouseLocal/redraw: see "Core API (WP0)" */ };
  provide<K extends keyof IslandHooks>(hook: K, fn: IslandHooks[K]): Disposer;
  provide<T>(service: `${string}.${string}`, impl: T): Disposer; // services: namespaced key, removed when the module stops
  use<T>(service: `${string}.${string}`): T | undefined;          // first provider; undefined = feature absent
  useAll<T>(service: `${string}.${string}`): T[];
  call<K extends keyof IslandHooks>(hook: K, ...args: Parameters<IslandHooks[K]>): ReturnType<IslandHooks[K]> | undefined;
  onVisibility(fn: (mode: IslandMode, prev: IslandMode) => void): Disposer;
}
export interface ModuleInfo { id: string; label: string; defaultEnabled: boolean; requires?: string[] }
export interface ModuleDef extends ModuleInfo { views?: ViewDef[]; tabs?: TabDef[]; settings?: () => HTMLElement; start(api: IslandApi): Disposer | void }
export function resolveEnabled(catalog: readonly ModuleInfo[], stored: Readonly<Record<string, boolean>>): Record<string, boolean> {
  const out: Record<string, boolean> = {};
  for (const m of catalog) out[m.id] = (stored[m.id] ?? m.defaultEnabled) && (m.requires ?? []).every((r) => out[r] === true);
  return out;
}
```
(There is no `legacy` field: the core-only tree has no legacy handlers.)

`core/hooks.ts` (the island imports THIS, never modules): `Hooks.provide/all/first/has/some/home`, `onMode(fn)`, `emitMode(mode, prev)`.
`Hooks.home()` = highest `priority` among `homeView()` results.

`core/compact.ts`: `Compact.set(owner, line|null): boolean` (true when it changed; never notifies State) and `Compact.resolve(otherPills: number, now?)`: highest priority, tie = most recent, ttl checked at draw time, a line is skipped when `otherPills > 0` only if it is not `overGrid`, not `urgent` and its priority is at most the pinned line's.

`StatusLine.card?: { art?: string|null; sub?: string; trail?: string; dim?: boolean }` (generic): the compact island draws `text` as line 1 beside a 24 px rounded cover (`art`; `null` = neutral square, `undefined` = no cover), `sub` as line 2, `trail` right-aligned (tabular digits) and the whole card dimmed with `dim`; ellipsis on overflow, width fits the content up to `COMPACT_MAX_W`. A card has no shimmer, so it adds no frame-loop work; priority and `overGrid` rules are unchanged. `api.avatar.level(v)` moves the ONE Mochi (squash, hop `LEVEL_HOP`, sway `LEVEL_SWAY`; never a mini).

`core/avatar.ts`: `Avatar.publish(owner, sig|null): boolean`, `Avatar.state(fallback, override, now?)` (override > strongest signal (tie = most recent, ttl at draw) > fallback), `Avatar.takeEmote()`.

`core/registry.ts` (the ONLY core file that imports `../modules`): `Scope` (add/dispose in reverse, errors logged), `Registry.init(host: IslandHost)`, `Registry.defaults(stored)`, `Registry.isOn(id)`, `Registry.apply(map)`: stop what went off (reverse catalog order), start what came on (views registered, `def.start(api)`, log `[module] start <id>`), `host.setTabs(...)` from running modules sorted by `tab.order`. `makeApi(id, scope, host)`: every disposable is added to the Scope; `interval` with `whenVisible` is disarmed when `State.mode === "hidden"` (via `onMode`) and re-armed after; `status.set` and `avatar.publish` call `host.redraw()` only when the resolver reports a change (NEVER `State.notify`); `stop(def)` also clears `Compact` and `Avatar` for that owner.
`modules/catalog.ts`: `MODULE_INFO` with the same ids/order/defaults/requires as the Rust `CATALOG`. `modules/index.ts`: `export const MODULES: ModuleDef[] = []` (M5 adds entries).

`core/layout.ts`: `CoreViewName` typed union (core views only), `IslandViewName = string`, `VIEW_LAYOUTS: Record<string, ViewLayout>`, `viewLayout(v)` (fallback to `overview`/`empty`), `registerLayout(v, layout): Disposer`; `ViewLayout` gains optional `extraHeight` (was `proposalRoom`), `botCenter?: {top,h}` (card the auto-centred bot sits beside; default `{top:42,h:84}`), `botTrack: {from,span}`, `glow?: false`, and `islandSize/botPosition` read those instead of comparing view names.
`core/state.ts`: `modules: Record<string,boolean>`, `Settings.modulesEnabled: Record<string,boolean>` (default `{}`). `core/bridge.ts`: `BootInfo.modules`.

`island/island.ts` (the island becomes the host; hook points, NO module imports):
- `Island implements IslandHost`; `actions` becomes a field; `open(view)` = `forceHome` + `expand(view)` (navigation, never pins).
- Home transition: `const r = Requests.front(); this.expand(r?.view ?? State.defaultView());` (a waiting request wins over the home tab).
- `fsm.keepAwake = () => Hooks.some("keepAwake")`; `compactLine()` = `Compact.resolve(State.otherTasks.length)?.text ?? ""`; `textOverGrid()` = `!!Compact.resolve(...)?.overGrid`.
- avatar state = `Avatar.state(State.focusTask?.state ?? State.avatarState ?? "idle", State.stateOverride)`; in `syncDom`: `const e = Avatar.takeEmote(); if (e) this.engine.triggerEmote(e);`.
- `setMode`: call `emitMode(mode, prev)` at the exact place where modules used to hook (before `updateWindowCollapsed`/`animateGeometry`).
- Frame loop: `busy` also includes `overlays.some(o => o.frame(now))`; draws overlays; `onCursor` forwards to `overlay.cursor`.
- `setView`/`expand`: guard for an unregistered view (log, fall back to `State.defaultView()`); `addView` removes the view and returns to default if it is on screen.
- Header (`buildHeader` in views.ts): gear + sound + the tabs from `setTabs(TabDef[])`; no built-in Home. A tab is lit when `State.view === tab.view` or the view declares `tabOf: <tab.view>` or `lightsHome` (lights the tab flagged `home`).
- Home (`homeOf` in core/hooks.ts, `State.defaultView()`): strongest `homeView` request, else the tab flagged `home`, else the first tab by `order`, else the core `empty` view (also the only layout fallback).
- `main.ts`: `Registry.init(island); Registry.apply(boot?.modules ?? Registry.defaults(State.settings.modulesEnabled)); await onEvent("modules-changed", Registry.apply);`
- Settings window (`settings/main.ts`): a "Módulos" section with one toggle per `MODULE_INFO`; a dependent is disabled and labelled "Requer <label>" while its requirement is off; writes `modulesEnabled`; re-renders on `modules-changed`.

Tests: `windows/tests/resolvers.test.ts` (node --test, strip-types): Compact (30 alone is shown; 50 `overGrid` beats 30; 100 beats 50; with `others=2` only `overGrid` or `urgent` lines (or ones above the pin priority) show; none -> null; tie -> most recent; expired ttl ignored), Avatar (override > signal > fallback), `resolveEnabled({})` gives the defaults and `{claude:false, voice:true}` leaves voice and upload false.

## Gate C checks (from `windows/`)

```
npx tsc --noEmit && npm run build && node --test tests/resolvers.test.ts
cd src-tauri && cargo check && cargo test
grep -rn "from \"\.\./modules" src/island                       # empty
grep -rnE "\.\./modules" src/core | grep -v registry.ts        # empty
# catalog: one source, src/modules/*/manifest.json (cargo test catalog_matches_manifests, tests/catalog.test.ts)
```
Runtime: with an empty `MODULES` the app behaves as the core-only build; the Settings window lists six toggles; flipping them writes `modulesEnabled` and the log prints nothing for modules that have no implementation yet.

## Risks (island.ts)
1. `emitMode` must sit exactly where the old module hooks were in `setMode`.
2. `VIEW_LAYOUTS[view]` must never be indexed with an unregistered view: use `viewLayout()`.
3. `status.set`/`avatar.publish` never call `State.notify` (no loop).
4. The frame loop's `busy` includes overlay frames, or overlays freeze.
5. Pass island methods as arrow functions (lost `this`).
6. `host.sync` runs on the main thread: never under the `Shared` lock.

## Status (branch refactor/modules)

All modules are ported (M5). The pre-refactor code is in git tag `m3-ok` (`git show m3-ok:<path>`).
Nothing below is verified at runtime beyond the checks in `docs/idle-baseline.md`.

| Module | Default | Notes |
|---|---|---|
| board | ON | TS only (no Rust, no `requires`). Owns the home tab ("Início") and the `overview` view; asks the owner of each pill for its card via `board.*` services (0.4.0) |
| claude | ON | Without the board it has no Início: home is its first tab (see "Home"). Backend `src-tauri/src/modules/claude`, frontend `src/modules/claude`. Integration news on its finished/error cards comes through the `board.news` service; it provides `board.card`/`board.pill`/`board.focus` for its own pills |
| media | ON | Mochi drag-out ghost lives in the module (core hooks: `mochiDrop`, `Overlay.cursor(down)`). `attach_window` and the core `inbox_ingest` share `core/inbox.rs` |
| upload | ON, requires claude | The drop animation starts after the island opens |
| timer | OFF | Countdown and stopwatch |
| voice | OFF | Parakeet (25 languages) through sherpa-onnx's CLI, see "voz, Parakeet". The "go to alert" hotkey belongs to claude |
| github, vercel, stripe, n8n, resend, calcom, notion | OFF | One module per service (group "Integrações"). One shared scheduler, no task while none is on. Services used: `board.card`, `board.news`, `board.focus`; hook, `avatar.tint` |

Known limit: the compact grid shows at most 4 mini pills (display limit, not a limit on modules).

## Core API (WP0)

Everything below is scoped to the module (disposed when it stops) and costs nothing while unused. Types live in `core/moduleApi.ts`.

- **Transport seam.** `kit/tauri.ts` owns `IS_TAURI`, `command`, `commandOrThrow`, `onEvent` (core/bridge re-exports them). `kit/app.ts` owns `App = { log, openUrl, openSettingsWindow, focusWindow, inboxIngest }`; `Bridge` spreads `...App`, so core callers did not change. A module's own Rust commands go through its own bridge.ts on `kit/tauri`.
- **Kit rule.** `src/kit/**` may value-import only `kit/*` and `@tauri-apps/*`; from `core/` and `mochi/` only `import type`. Moved into the kit (the old re-exports are gone; import from the kit): `kit/canvas.ts` (`wipe`), `kit/card.ts` (`card`, `washRGBA`, `Wash`), `kit/palette.ts` (`botGlowColor`).
- **Constants/types.** `BAND`, `PANEL_H = 320`, `EXPANDED_W = 640` and `export type { Pill }` live in moduleApi (import them from `core/moduleApi`; layout keeps no re-export); `FreeMochi`, `MochiSprite` too.
- **Pills (read).** `all(): readonly Pill[]`, `get(id): Pill | null`, `front(): Pill | null` (= `State.focusPill`, first pill when none is focused), `others(): readonly Pill[]` (every pill but the front). Read-only views of all modules' pills; writes stay owner-scoped (`set`, `remove`, `focus`). `pills.clear` was removed.
- **Island.** `onChange(fn): Disposer` (after every State change; a throwing `fn` is logged, not propagated), `home(): string` (live `State.defaultView()`; `"empty"` with no module), `mouse(): {x,y}` (screen px), `mouseLocal(): {x,y}` (relative to the island's top-left), `redraw(): void` (next frame). Removed: `isVisible` (use `mode() !== "hidden"`) and `layoutHint` (a view that changes height uses `ViewHost.height` / `ctx.onResize()`).
- **Sound.** `api.sound = { play(name: string): void }`. `register` is gone along with `Sound.register`.
- **Mochi.** `api.mochi.mini(pill, size): HTMLElement`; `free(color, mood, size, eyes?): FreeMochi { el; set(color, mood) }` (`set` re-adds the canvas to the live set, so a reused crew member never freezes); `sprite({ overhang? }): MochiSprite { update(dt); draw(ctx, w, h); setState(m, instant?); emote(e, ms?); color(hex | null) }` for a canvas the module owns and ticks (`emote` takes milliseconds, default 1800). Mini and free canvases are ticked by the island's loop; the island prunes detached ones in every `syncDom`, so modules never call `pruneMiniBots`.
- **Removed:** `api.invoke`, `pills.clear`, `sound.register`, `island.isVisible`, `island.layoutHint`, and the unread `State.lastActivity` / `effectiveState`.
- **Sanctioned seams (final state, 0.5.0).** A module reaches the island only through `core/moduleApi` (types, constants, `resolveEnabled`) plus `kit/*`. Its own Rust commands go through its `bridge.ts` on `kit/tauri`; settings sections use `kit/app` and `kit/tauri`; another module's features come only through `modules/<id>/api.ts` or a `provide`/`use` service (voice sends prompts via the `claude.launchPrompt` service). No `State`, `Bridge`, `Sound` or `mochi/*` imports. The ratchet is zero.
- **Audit lints** (`scripts/neutrality-audit.mjs`, zero enforced; `scripts/neutrality-ratchet.json` mirrors it): a module may value-import from `core/state` only `State` (and that counts as a stateImport; any other name counts as a foreign core import); new `crossModuleImports`: a module may value-import another module only through its `api.ts` (`import type` is free); the kit rule is a plain finding; dead `Settings` fields are also looked up in `src/settings/**` and `src/main.ts`.
- Tests: `tests/harness/moduleApi.test.ts`.

## Neutrality baseline

`npm run neutrality-audit` (fails by default, exit 1 on any finding; `-- --warn` only prints; `-- --verbose` lists lines; `npm run check` = tsc + test + idle-audit + this). Findings = hits in code, warnings = comment-only hits. Baseline at M0 (before M1/M2): **172 findings, 99 warnings**.

```
file                                    findings  warnings
src-tauri/src/core/drop_target.rs              3         1
src-tauri/src/core/hotkeys.rs                  6         0
src-tauri/src/core/inbox.rs                    3         4
src-tauri/src/core/island.rs                   0         2
src-tauri/src/core/platform/mod.rs             0         2
src-tauri/src/core/platform/windows.rs         0         2
src-tauri/src/core/settings.rs                 8         0
src-tauri/src/lib.rs                         135         4
src/core/anim.ts                               0         2
src/core/badge.ts                              1         0
src/core/bridge.ts                             0        43
src/core/hooks.ts                              0         1
src/core/layout.ts                             3         0
src/core/moduleApi.ts                          0         6
src/core/registry.ts                           0         1
src/core/sound.ts                              1         0
src/island/fsm.ts                              0         1
src/island/island.ts                           0         6
src/mochi/engine.ts                            4         0
src/settings/main.ts                           3         1
src/kit/code.ts                                0        12
src/kit/icons.ts                              1         7
src/kit/palette.ts                           0         4
src/views/views.ts                             4         0
TOTAL findings 172, warnings 99, allowlisted 4
```

Historical (M0 baseline). Final state (0.7.0): `TOTAL findings 0, warnings 0, allowlisted 0` and `idle-audit` `0 finding(s), 0 not allowlisted`; both allowlists are empty (see "Final state (0.7.0)").

## Module CSS (M2)

- `src/style/index.ts` imports only the shared sheets (ui, core, text, kit panel/code, settings). Every module imports its own sheets from its `index.ts` (board: board; claude: base, chat, claude; upload; integrations (in `provider.ts`); media; timer).
- `src/main.ts` imports `./style` before anything that reaches `modules/index`, so module sheets land AFTER the shared ones (needed for ties such as `.sess-newbtn` vs `.btn`).
- Inter-module order = the glob order of `modules/index.ts` (M8: alphabetical by folder: claude, integrations, media, timer, upload, voice), NOT the catalog order. M8 moved only the upload sheet (after integrations/media/timer); the single selector pair that crosses (`#island.upload-on #bot-canvas` vs `#island.ghost-on #bot-canvas`) has identical declarations, so the cascade is unchanged. Sheets that were interleaved before (upload between claude chat and panel; integrations between claude panel and claude.css) now follow all claude sheets; checked: no tie between rules that can hit the same element.
- The settings window must never import a module `index.ts` (it would pull the island CSS: `html,body{overflow:hidden}`). It loads `src/modules/settings.ts` (`SETTINGS_SECTIONS`, glob of each folder's `settings.ts` export `settingsSections: Record<moduleId, SettingsSection>`); each module's `settings.css` is imported from its `settings.ts`. `ModuleDef.settings` was removed.

## Hooks and services (M3/M4)

Core hooks (generic, the island calls them): `homeView`, `keepAwake`, `pillOpen(taskId)` (a pill's arrow), `avatarClick()` (Mochi clicked; true = a module took it, no slap), `avatarPull()` (Mochi pulled out of the island).

Services are module-to-module and invisible to the core: `api.provide("<module>.<name>", impl)`, `api.use<T>(key)` (first provider) and `api.useAll<T>(key)`. Keys and types live ONLY in the owning module's `api.ts` (types only; consumers `import type`). They are dropped when the provider stops; a consumer treats `undefined` as "feature absent".

| Key | Provider | Consumer | Type |
|---|---|---|---|
| `claude.launchFile` | claude | media ("Abrir no Claude" entry), upload | `(path, ingest) => Promise<void>` |
| `board.card` | every module, for the pills it owns (claude: its session, idle and agent cards; each integration its own) | board home, left slot (first non-null) | `(taskId) => BoardCard \| null` |
| `board.news` | each integration, for its own pill | claude finished/error cards | `(taskId) => BoardNews \| null` |
| `board.pill` | claude (Claude's pill name, agents' badges) | board list | `(taskId) => BoardPill \| null` |
| `board.focus` | every module, for the pills it owns | board list (a click on a pill) | `(taskId) => void` (the owner calls `api.pills.focus`) |
| `board.host` | board | integrations (github: home is its panel while the board is absent) | `true` |

The board (`modules/board`, types in `board/api.ts`) owns the home. It draws the pill list and the empty note itself and nothing pill-specific: the left card of a pill is asked of the modules (`useAll`, lazy, first non-null; a pill nobody answers for gets a plain name card). Providers `import type` from `board/api`; the board imports no module. Without claude the board, the integrations and any module with pills work; with only the board on, home shows the empty note. `BoardCard` carries `key`, `build(actions)`, and optionally `sync`, `open` (the whole card is a button; the board plays the blip), `hint`, `room` (extra island height) and `target` (the arrow works). `askPill` lives in `kit/ask.ts`. Home tab and the `overview` view (a view name; its kit layout class is `.home`) are the board's; `tabOf`/`lightsHome` keep lighting the tab flagged `home`.

## M6/M7 - settings, events and commands leave the core

`Module` (core/host.rs) gains default methods; the host loops over every module, so lib.rs names none:

| method | when | use |
|---|---|---|
| `setup(&AppHandle)` | once per module in the builder `setup`, on or off | register Tauri state only (claude: `pipe::Pending`). No threads, no timers |
| `migrate(&mut Settings) -> bool` | after load, before sync | legacy keys -> `modulesEnabled` / own keys; only fill what is missing |
| `on_save(current, incoming)` | `save_settings`, every module | keep Rust-owned keys (claude: wslHooks/wslPrompted/hooksInstalled), clean values (alertHotkey), legacy mirrors (voiceEnabled) |
| `boot(&mut Settings)` | `boot`, module on | refresh state the window must see fresh (claude: hooksInstalled) |
| `pause(bool)` | tray Pause, every module | integrations parks its scheduler (static flag, set even when off) |

`settings::fill_defaults(CATALOG, s)` is the only generic migration: ids still missing get `default_enabled`. `ModuleHost::migrate` runs the modules first, then it.

Core events are generic: `hotkey-error {name, error}` (one per registered name; "" = fine) and `inbox-added` (path of a file that came onto the island).

Module commands are named `<id>_*` (claude_*, media_*, voice_*, github_*, n8n_*; shared integrations use `integrations_*`). The list lives in `modules::handler!` (modules/mod.rs), which expands to one `tauri::generate_handler!`; lib.rs passes only the core commands: `modules::handler!(boot, save_settings, ...)`. A new module command is added in that macro.

## Pin request queue (M3)

`State.isPinned` is read-only and derived; modules never write it. A module asks for the screen with `api.island.request({ view, priority, pin?, ms?, quiet? })` (returns a Disposer; `core/requests.ts`, pure and DOM-free).

- One list in the core, each request stamped with its owner; all of a module's requests are disposed when it stops (its Scope). Front = highest `priority`, the newest wins a tie.
- `State.isPinned` = island expanded AND the front request has `pin`. `fsm.pinned` is written in ONE place (`Island.syncPin`). Esc, click-outside and the auto-close countdown only act when nothing is pinned.
- A new request that is not in front is queued: the view does not switch. A new front opens the island on its view (`quiet: true` queues and pins without opening, for a request that must not yank the view). Disposing the front shows the next request's view while the island is open; with no next one the pin is gone and the auto-close timer starts as usual. Disposing one request never touches another module's.
- `ms`: the request disposes itself after that long (replaces `open(view, {pinMs})`). `api.island.open(view)` is plain navigation.
- `api.island.busy()` (replaces `pendingAlert()`): true while any pinned request exists.
- "Aguardar" / any close: the island folds and the requests stay but are *parked* (they do not pin an unrelated view that opens later). Hovering the hidden island, or the next home transition, reopens on the front request, pinned again.
- `HomeRequest` has no `pin`: `homeView` only says where home is. Pinning is only through `request`.
- In use: claude approval 100 / question 90 (one request tracks the card in front, `Claude.syncRequest`), voice 40 (one request across listening, transcribing, review and error), media drop 20 with `ms`. A voice card never takes the screen over an approval; Esc on voice no longer unpins an approval and an approval being answered no longer unpins a voice transcript.

## Focus, pause and settings (M4 closing the back doors)

Modules read `State` (pills, focusId, mode, view) but never write it; the three things they used to write or cast go through the API.

- **Focus** (`api.pills.focus(id): Disposer`). Accepts a pill the module owns, or the pill being opened while a `pillOpen` reaction runs (`api.call("pillOpen", id)`); anything else is ignored. `core/pills.ts` owns the fallback: the first pill put in front when none is, and when the front pill is removed focus moves to the first one left. The returned function gives the front back to the pill it took it from, only if the module's pill still holds it and the old one still exists (integrations' GitHub news borrows the front this way). `State.focusId` is written only by `core/pills.ts` and the registry.
- **Pause** (`api.paused()`, `api.onPause(cb)`). `State.paused` is a getter; `main.ts` flips it with `State.setPaused(on)` (tray Pause / Settings / Open), which calls the listeners with the new value, once per change. A module's listeners go with its Scope.
- **Settings** (`api.settings<T>()`, `api.saveSettings(patch)`). The manifest declares `settingsDefaults` (key -> default; new keys start with the module id, old flat keys such as claude's `idleOpen` keep their names; `tests/catalog.test.ts` checks it). `settings()` is a frozen snapshot of those keys only (missing ones from the defaults); read it again after a save. `saveSettings` throws for a key not declared, updates the snapshot at once and sends only the given keys. The settings window gets the same through the section's argument (`SettingsSection = (s: ModuleSettings) => ...`, `core/moduleSettings.ts`).
- **Rust merge.** `save_settings(patch)` replaces the old whole-object save: under the `Shared.settings` mutex it merges the patch's top-level keys onto the stored settings (`settings::merge_patch`; unknown keys stay in `extra`, a wrongly typed known field refuses the whole patch), then runs `on_save` (Rust-owned keys survive) and writes the file as before (same bytes, corrupt-file guard in `load` untouched). The island's own saves send their one field; the settings window sends only the core fields (sound, intervals, screen, autostart, `modulesEnabled`) and never module keys, so a stale window cannot undo a `saveSettings(patch)` from the island, and the reverse. Two windows writing the same key: last write wins. Tests: `settings.rs` (`patch_*`), `tests/harness/api.test.ts`.
- **Lint.** `stateWrites` is 0 and the boundary lint fails by default (`--warn-lints` only prints). `stateImports`, `foreignCoreImports`, `crossModuleImports` and `deadFields` are 0 too: zero is the rule, enforced whatever the ratchet file says.

## Pills, badges, moods, sounds (M5 neutrality)

- **Pill** (`core/state.ts`): `{ id, label, color, mood, emote?, eye?, badge?, owner? }`. A module puts pills in the compact grid / overview row through `api.pills`: `set(pill, at?)` (a new pill needs `label` + `color`; later calls patch fields, `null` clears `emote`/`eye`/`badge`), `remove(id)` (`clear()` is gone: remove each id). `at`: `"start"`, `{ after: id }` (missing anchor = start), `{ before: id }` (missing anchor = end), default the end. The registry stamps `owner` (a module cannot touch another's pill) and removes all of a module's pills when it stops (focus moves off a removed pill). Modules never write `State.pills`. Data only one module needs (the steps of an agent pill) stays in that module, keyed by pill id.
- **Badge**: `"alert" | "done" | "error"` (`core/badge.ts`). Old names (`approval`, `finished`) are no longer accepted.
- **Mood** (`BotStateName`): the 11 built-ins `idle working thinking searching alert ask error done waiting sleeping dizzy`, plus any `"<moduleId>.<local>"` a module defines (see "Moods, emotes and sounds a module defines"). Old names (`approval`, `question`, `finished`, `ratelimit`) are no longer accepted by `api.avatar.publish` / `api.pills.set`; `Mochi.setState` ignores unknown moods. Sound names are the neutral ones and match `sounds/<name>.wav`. Emote names are unchanged. View names (`approval`, `question`, `finished`) are Claude's own views, not moods.
- **Sounds**: neutral names (`SOUND_NAMES` in `core/sound.ts`) are the WAV file names in `sounds/`. `api.sound.play(name)` plays one of them or one the module registered with `api.sound.register(local, url)`.
- **Status priority**: the core only says "higher wins, tie goes to the most recent" (+ optional `BAND`). Numbers the shipped modules use today:

| Priority | Who |
|---|---|
| 100 | claude: approval pending |
| 90 | claude: question pending (`BAND.URGENT`) |
| 80 | error |
| 60 | notices (`BAND.NOTICE`, the core's `#notice` owner); claude "pronto" (finished); water / break / timer-finished notices |
| 50 | timer (running countdown, `overGrid`) |
| 40 | voice |
| 35 | the pinned line (`BAND.PINNED`, core-assigned to the one source the user pinned; `overGrid`) |
| 30 | claude activity ("working", `BAND.ACTIVE`) |
| 12 | the last-opened module's source line (core-assigned: `BAND.AMBIENT + 2`) |
| 10 | clock (`BAND.AMBIENT`) |

Priorities 20 (media) and 10 (integrations) used to be listed here; no module publishes them any more. Ties go to the newest, except that the core's notice beats a plain line. Beside other non-ambient pills the compact island shows only `overGrid` lines, urgent lines (`StatusLine.urgent`: approval, question) and, while a pinned line exists, every line stronger than the pinned one (`Compact.resolve`); so questions, "pronto", voice, timer and notices pass over the pinned line in every case, then it returns.

### One-line sources, the pinned line and the focus time

- **One focus time ("Tempo de foco").** `compactHideInterval` (seconds the minimized island stays up before it hides; 0 = never) is the only focus time. The board's primary pick (`api.island.focusMs()`), the implicit tab focus (`core/holds.ts: focusMs`) and the last-opened line all use it; "never hides" counts as 60 s for them. The old key `focusHoldMinutes` is still read and written in `settings.json` (never deleted, Rust keeps it) but nothing uses it, and there is no one-time migration of its value: the "Voltar à aba" control was removed and the reopen window is now the hide interval; the Hub shows one control, "Tempo de foco".
- **`api.status.source(key, { label, view? }) => { set(line | null), dispose }`.** Registers the source `<moduleId>.<key>` (`key` is `[a-z0-9-]+`; registering again replaces; removed when the module stops). `set` takes a `StatusLine` (text, `icon` drawn before the text, `dim`, `card`); its `priority` and `ttlMs` are ignored, the core assigns the band, and `view` defaults to the source's `view`. `null` means no content.
- **When a source line shows.** (1) It is the pinned one (core setting `pinnedLine`, a flat string in `settings.json`, default `""`, ONE at a time: pinning another replaces it): shown whenever the island is compact, at `BAND.PINNED` (35, `overGrid`), above agent "working" lines and below voice, timer, notices, alerts and questions; those still pass over it for their normal time and then the pinned line returns. (2) Else it is the first source with content of the module whose view the user left last (`core/pin.ts`): shown at the ambient band (12) for the focus time (`Pin.setLast`, one core timeout; also ends when the island hides, even with "never hide" on, where the focus time is 60 s); below everything else and hidden by any non-ambient pill. A click on a shown source line opens its `view` (after a waiting request and a shown notice). A pin whose module is off is ignored (not erased).
- **Auto-release.** When the pinned source exists but has had no content (`set(null)`) for 5 minutes (a source that has nothing to say, like no music playing; Clima shows a dim "sem dados" / "sem cidade" placeholder while pinned instead, so offline or no city never loses the pin), the pin is cleared (and saved). One core timeout, armed when the source goes null, cancelled when content returns or the pin changes; nothing runs otherwise.
- **API.** `api.status.pinned(key)` and `api.status.pin(key, on)` toggle the module's own source; `kit/pin.ts: pinButton(api, key) => { el, sync() }` is the pin button views embed (titles "Fixar na ilha" / "Soltar", `aria-pressed`). The Hub's "Linha da ilha" section shows what is pinned with a "Soltar" button. `api.status.anyPinned()` is true while any source of any module is pinned.
- **Plain text.** Source lines are published with `still: true` (core-set, `StatusLine.still`): no shimmer, no entrance animation, the text swaps instantly and the frame loop stays idle; value updates every few seconds never re-trigger an animation. Agent activity lines keep the shimmer. The compact width of a still line snaps to 16 px steps so a changing value does not make the island twitch.
- **Pin button placement.** `.pin-btn` is `position: absolute; top: 10px; right: 12px`, 24 px hit area, no layout space: it sits at the top-right of the nearest positioned ancestor, so the view's body container must be `position: relative`. Add the core class `.pin-room` (`padding-right: 48px`, `style/core.css`) to the container (or to a heading row) so content does not run under the button.
- **Shipped sources.** `nowplaying.track` (the cover card), `weather.now` (icon + temperature) and `sysmon.usage` ("Uso do PC", CPU/RAM %). Weather note: while `weather.now` is pinned the forecast is fetched once at start and then refreshed every 30 min by one `api.interval(..., { whenVisible: true })`, armed only while pinned and the island is visible (a hidden island polls nothing; on return a cache older than 30 min is refreshed). So a pinned weather line talks to open-meteo every 30 min while the island is visible; unpinned, nothing runs in the background.
- **Timer glance.** Timer setting `timerGlance` (bool, default false): with a timer or pomodoro running, every focus time one short `api.island.notice` (`peek: true`, 3 s, key `timer-glance`) shows the remaining time, even when the island is hidden. One `api.timeout`, re-armed after each fire, cancelled when the timer stops or the module is switched off.

## Rust modules are zero-edit (0.6.0)

A Rust module is a folder: `src-tauri/src/modules/<id>/mod.rs`. No other Rust file is edited. `build.rs` finds every folder holding a `mod.rs`, declares `pub mod <id>;`, generates `registry()` and the command routing (`handlers()`), and reads the catalog from `src/modules/*/manifest.json`. The id must be in a manifest (shared with the TS side). Full text and a template: `windows/src-tauri/src/modules/README.md`.

The folder's `mod.rs` exports:

```rust
pub const PREFIXES: &[&str] = &["<id>_"];       // every prefix ends with '_'; commands are routed by prefix
pub fn modules() -> Vec<Box<dyn Module>>;        // the Module impls (an empty vec when there is none)
pub fn handler() -> crate::core::host::Handler;  // crate::core::host::handler(tauri::generate_handler![...])
```

Build-time checks (`build.rs` panics): a prefix does not end with `_`; one folder's prefix starts another's; a `#[tauri::command]` under `<id>/**` does not start with one of its prefixes; a core command (anywhere else under `src/`) starts with any module prefix. Audit rule R (`neutrality-audit`) closes the TS side: every string given to `command`/`commandOrThrow` in `src/modules/**` must start with a prefix some folder declares. A catalog id with no folder (TS-only module) is on/off by setting only.

## Moods, emotes and sounds a module defines (0.6.0)

Mochi's vocabulary is data (`mochi/moods.ts`): the 11 built-in moods are rows; a module adds its own with the API, no core edit.

- `api.avatar.defineMood(local, def: MoodDef)` returns `"<moduleId>.<local>"`; `api.avatar.defineEmote(local, def: EmoteDef)` likewise. Use the returned name in `avatar.publish`, `pills.set` (`mood`, `emote`), `mochi.free` / `sprite`. `api.avatar.glow(mood)` returns `{ color, opacity }` for any mood (what the expanded island glows with; idle's for an unknown name).
- `MoodDef`: `color` (#RRGGBB body), `tint?` (0..1), `eye` (`pill wide dot line flat happy closed spiral heart star tired wink cup`), `badge?` (`{ kind: dots|bang|question|dot, color? }` or `null`), `glow?` (`{ color, opacity }`, default `color` at 0.65), `motion?` (`bounces scans breathes zz sweat look tilt`), `enter?` (`none blink hop shake roll roll2 spark-roll sweat`, default `blink`), `sound?` (played on entering).
- `EmoteDef`: `eye`, `ms?` (default 1800), `particles?` (`{ kind: heart|star|spark|z, n }`), `blush?`, `motion?` (`hop tilt squash none`), `sound?`.
- Sounds: `api.sound.register(local, url)` (same-origin URL, throws otherwise) returns `"<moduleId>.<local>"`; `MoodDef.sound` / `EmoteDef.sound` and `api.sound.play` take it. A name that is not loaded stays silent.
- Namespacing: the API prefixes every name with the module's own id, so a module cannot define or replace another's names or a built-in.
- Lifecycle: everything a module defines is removed when it stops. Anything still wearing a removed mood draws as `idle` (the fallback for any unknown mood); a removed emote does nothing; a removed sound is silent. Defining the same name again replaces the earlier definition, and the earlier disposer then leaves the new one alone.

## Kit public API (0.6.0)

`src/kit` is the module-agnostic UI kit. Its classes are public and live in kit stylesheets only; modules dress their DOM in them through the builders and add their own prefixed classes on top.

| Namespace | Stylesheet | Builder | What |
|---|---|---|---|
| `pane-*` | `kit/pane.css` | `panel()` (`kit/panel.ts`), `row()` (`kit/list.ts`) | A panel: `.pane-view .pane-card .pane-side(.pane-side-who) .pane-col .pane-main .pane-head .pane-list .pane-code`; rows `.pane-row .pane-row-icon .pane-row-title .pane-row-where .pane-right .pane-ago .pane-file .pane-file-status` |
| `tile-*` | `kit/tile.css` | `tile()` (`kit/tile.ts`) | The home card: `.tile-card` (`detail` variant), `.tile-head`, `.tile-status`, `.tile-actions` |
| `diff-*`, `code-*`, `file-ext`, `hl-*` | `kit/code.css` | `diffLine()`, `plusMinus()`, `extBadge()` (`kit/code.ts`) | A diff: `.code-diff`, `.diff-line` (`.add .del .hunk`; `.n .s .t .gone`), `.diff-pm` (`.diff-add .diff-del`), the file badge |

- `panel({ cls?, side?: { title, sub?, body? }, main })`, `tile({ title, sub?, dot?, status?, actions?, cls? })` and `row({ icon, title, where?, ago?, status?, cls?, attrs? })` produce exactly the markup modules used to write by hand (`tests/harness/kit.test.ts` compares each with the old literal's `outerHTML`).
- CSS variables a module may set on an ancestor: `--tile-inset` (left room of `.tile-card` for the avatar, default 108px), `--pane-side-w` (width of `.pane-side`, default 113px), `--pane-side-top` (its top padding, default 119px).
- The audit keeps it honest: rule K (kit imports only kit and `@tauri-apps/*`) and K2 (kit CSS uses only kit prefixes; a module stylesheet may not define a class in a kit namespace).

## Home (0.6.0)

Home is the strongest `homeView` request, else the tab flagged `home`, else the first tab, else `empty` (`core/hooks.ts: homeOf`). With the board on, `overview` is home. With the board off there is no Início: modules that have their own surface may ask for home (`github` returns `{ view: "github", priority: 5 }` while `board.host` is absent), otherwise home is the first tab by order (Claude's Sessões, timer, media...), else `empty` ("Nenhum módulo ativo"). Turning the board off while Início is on screen sends the island to the new home. `tests/harness/home.test.ts` covers board off + claude on, board on, the board turned off while shown, and both off.

## How to add a module (M8)

Goal: a module is one folder, `src/modules/<id>/`. Nothing in `core/`, `island/`, `settings/` or `lib.rs` changes.

1. `manifest.json`: `{ "id", "label", "default", "requires"?, "group"?, "order", "devOnly"?, "settingsDefaults"? }` (an array when a folder holds several modules, as `integrations/`). `order` is start order and settings order (a requirement needs a lower `order`; ties break by id). `devOnly: true` = debug builds only (TS: `import.meta.env.DEV`; Rust: `#[cfg(debug_assertions)]` in the generated catalog), so release catalogs and `settings.json` never list it.
2. `index.ts` (found by `modules/index.ts`; only `src/boot/*.ts` import `modules/`): exports a `ModuleDef` (`{ id, views?, tabs?, start(api) }`). `modules/index.ts` finds it by `import.meta.glob("./*/index.ts")` and takes every export that has `id` and a `start` function. Import the module's own CSS here. Use only `core/moduleApi` types and what `api` gives; never import another module (share through `api.provide` / `api.use`).
3. Optional `settings.ts`: `export const settingsSections = { <id>: (settings) => ({ el, dispose? }) }`; the settings window renders it while the module is on. Settings values live in the flat `settings.json` (unknown keys travel in `extra`): declare them in the manifest as `settingsDefaults` with keys prefixed by the module id, read with `settings.get<T>()` / `api.settings<T>()`, write with `settings.save(patch)` / `api.saveSettings(patch)`.
4. Optional Rust side, only if the module needs native code: create `src-tauri/src/modules/<id>/mod.rs` with `PREFIXES`, `modules()` and `handler()` (see "Rust modules are zero-edit"). Nothing else changes. A catalog id with no folder is fine: the host treats it as on/off by setting, with no start/stop.

### Recipe: a TypeScript-only module

1. `src/modules/<id>/manifest.json` (`id`, `label`, `default`, `order`, ...).
2. `src/modules/<id>/index.ts` exporting a `ModuleDef`: views (build them with the kit atoms: `panel()`, `tile()`, `row()`, `rowOf`, `paneHead`, `diffHunk`, ...; never type a kit class), tabs, `start(api)`. Define moods/emotes/sounds with `api.avatar.defineMood/defineEmote` and `api.sound.register`. To be home when there is no board, provide a `homeView` hook gated on `api.use("board.host") === undefined`.
3. Its CSS next to it, with the module's own prefix; reuse kit classes, never redefine them.
4. `npm run check` (tsc, unit tests incl. `tests/audits.test.ts`, harness, idle-audit, neutrality-audit) must stay green; ratchet counts stay 0 and the allowlists stay empty. Timers in a settings section go through the `ui` argument (`ui.timeout`); Rust threads/tasks through `ctx.spawn` / `ctx.spawn_async` / `ctx.spawner()`.

### Recipe: a module with Rust code

Steps 1 to 4 above, plus `src-tauri/src/modules/<id>/mod.rs`: `pub const PREFIXES: &[&str] = &["<id>_"];`, an `impl Module` (`start`/`stop`/`apply`; threads only through `ctx.spawn`), `pub fn modules()`, `pub fn handler()`. Name every `#[tauri::command]` with the prefix and call it from the module's bridge by the same name. Then `cargo check` and `cargo test` in `src-tauri` (`build.rs` runs the collision checks).

### Audit rules a module must pass (`npm run neutrality-audit`, part of `npm run check`)

- Ratchet zero: `stateImports`, `stateWrites`, `foreignCoreImports`, `crossModuleImports`, `deadFields` all 0 (the count is zero regardless of the ratchet file).
- Names: no module names or prefixes in core code, core CSS or core comments; no legacy mood/badge/sound aliases.
- K: the kit imports only kit and `@tauri-apps/*`. K2: kit CSS uses only kit prefixes, and no module stylesheet defines a class in a kit namespace (`pane-`, `tile-`, `diff-`, `code-`, `file-`, `hl-`).
- R: every command a module bridge calls starts with a prefix some Rust folder declares.
- K3: no kit class spelled in a module (see "Final state (0.7.0)"). Zero allowlist.
- `idle-audit`: no raw timers, top-level listeners or thread spawns in modules. Zero allowlist.

Catalog: `build.rs` generates Rust `CATALOG` from the manifests; TS builds `MODULE_INFO` from the same files. Node tests cannot use `import.meta.glob`: `modules/resolve.ts` (`buildCatalog`, `collectDefs`) is pure and `tests/catalog.ts` feeds it manifests read from disk.

Honest limits: (a) glob order is alphabetical by folder, so module CSS must not rely on cascade order between modules; (b) `devOnly` modules' JS is still in the release bundle (never started, not in the catalog); (c) `order` must be unique in practice for a stable start order across modules written by different people.

## Shared UI kit and CSS conventions (0.3.1)

- `src/kit` is the shared, module-agnostic UI kit: `dom.ts`, `icons.ts` (header glyphs and icons used by 2+ modules), `format.ts`, `palette.ts`, a parametrised code/diff view (`code.ts`, `code.css`, `diff-*` classes) and the panel kit (`pane-*` classes, `pane.css`). Modules and core may import `kit/*`; `kit/` imports nothing from `modules/`, `island/`, `core/state` or `core/bridge` and its CSS uses no module prefix (enforced by `neutrality-audit`, scope includes `src/kit/**`). `src/views` keeps only the core header/views host (`views.ts`). `style/index.ts` imports `../kit/pane.css` and `../kit/code.css` at their old cascade positions.
- A module's own icons live in `modules/<id>/icons.ts` (`ICONS = { ...CORE, ...own }`). `tile-*` is the home card layout (`board.css`); modules dress their `board.card` in it.
- Module prefixes (`sess-`, `gh-`, `int-`, ...) are forbidden in core selectors: `neutrality-audit` derives them from `modules/*/*.css` and fails the build on a hit. The audit also fails on comments that name a module.
- Mood, badge and sound aliases of the old names were removed in 0.3.1 (`alert`, `ask`, `done`, `waiting`; `alert.wav`, `ask.wav`, `wait.wav`).

## Behavioural neutrality

`neutrality-audit` checks names; these checks look at behaviour. (happy-dom does no layout, so geometry is never asserted.) Both are in `windows/`.

- **Headless harness** (`npm run test:harness`, part of `npm run check`): vitest + happy-dom (`vitest.config.ts`, `tests/harness/`). `modules/index` and `modules/catalog` are mocked so the island boots with only `clock` (dev module) and `tests/harness/dummyModule.ts` (2 views, a pill, an overlay, a pin request; no Rust). Canvas, Path2D, `@tauri-apps/api` invoke/listen are stubbed and recorded; timers and rAF are fake. It asserts: greeting ends in compact, a status line shows, a click opens the home tab and the header lists every registered tab, `api.avatar.emote` reaches the engine, hovering the bot 1.9 s triggers `love` and `ensureRunning`, `Registry.apply` with no modules lands on `empty`, zero `console.error`, and no recorded command or event named `claude_`, `github_`, `voice_`, `media_` or `integrations_`. happy-dom does no layout, so geometry is not asserted. `tests/harness/requests.test.ts` drives the request queue through the island (two modules, priorities, `ms`, module stop, Aguardar + hover reopen).
- **Lints** (in `scripts/neutrality-audit.mjs`, FAIL by default when any count is above zero; `scripts/neutrality-ratchet.json` stays at 0/0/0/0/0 with `reasons` of "Zero is the rule"; `--warn-lints` only prints; `--write-ratchet` rewrites it keeping `reasons`):
  - *Boundary*: `src/modules/**` must not value-import `State` from `core/state` (`stateImports`), write `State.<field> =` (`stateWrites`), or value-import core other than `core/moduleApi`, `kit/*` (`foreignCoreImports`). `import type` is always fine. Offenders are printed per module.
  - *Dead fields*: every field of `Settings`, `AppState`, `ViewLayout` and `IslandApi` must be read in `src/{core,island,views,mochi}` (`deadFields`). `IslandApi` is implemented by the core and read by modules, so its fields count as used when any file except `moduleApi.ts` and `registry.ts` reads them. A field only written, or only read by modules, is listed with how often modules mention it.

## Final state (0.7.0)

- **Composition root.** Only `src/boot/island.ts` and `src/boot/settings.ts` import `modules/` (`modules/index`, `modules/catalog`, `modules/settings`); they pass the module list to `startIsland(MODULES, MODULE_INFO)` / `startSettings(MODULE_INFO, SETTINGS_SECTIONS)`. `index.html` / `settings.html` load the boot files. Core and settings code import no module (rule 1 has no exception).
- **SettingsUi.** A settings section is `(settings, ui: SettingsUi) => { el, dispose? }`; `ui.timeout(fn, ms)` is the only timer a section may use: the settings window clears them when the section is rebuilt or the window unloads. Modules never call `setTimeout` themselves.
- **Rust tasks.** `ctx.spawn(|stop| ..)` / `ctx.spawn_async(fut)` / `ctx.spawner()` (a cloneable `Spawner`, for code that starts work later, e.g. per connection) register every thread/task with the module's `TaskSet`; stopping the module sets the stop flag, joins threads and aborts tasks. `SharedTask::new()` / `.ensure(fut)` is the one exception: a module-owned `static` outside the ctx (the integrations scheduler), alive only while a caller needs it and ended by that module, not by the host's `TaskSet`. `idle-audit` flags `SharedTask::new` and `static ... TaskSet` anywhere in `src-tauri/src` except `core/host.rs` and `modules/integrations/scheduler.rs` (path-based, no allowlist). A task pushed after the module stopped is aborted (async) or dropped (thread) at once; threads already see the stop flag. Consequence: the Claude hook pipe's in-flight connections are aborted when claude stops. Raw `thread::spawn`, `async_runtime::spawn`, `spawn_blocking` and `thread::Builder` are flagged by `idle-audit` anywhere in `src-tauri/src/modules/`.
- **Kit atoms** (one fixed tag + class each; the outerHTML equals the literal it replaces, checked in `tests/harness/kit-atoms.test.ts` and, for whole screens, by the `tests/harness/__markup__` snapshots in `markup.test.ts`). Kit classes (`.pane-*`, `.tile-*`, `.diff-*`, `.code-*`, `.file-*`, `.hl*`, `.home`, `.left`, `.right`, `.solo`, `.left-body`, `.card`, `.wash`, `.view`) are spelled only in the kit:
  - `kit/card.ts`: `card(wash | {wash?, cls?}, ...kids)`, `view(...kids)`, `washRGBA`
  - `kit/panel.ts`: `panel({cls?, side?, main})`, `paneHead`, `paneTab`, `paneSub(cls?)`, `paneBadge()`, `paneAside()`, `paneIcon(attrs, ...kids)`, `paneList(cls?)`, `paneMain`, `paneCode(cls?, ...kids)`, `paneCodeLead(lead, ...kids)` (module class first), `paneEdge(el, on)`, `PANE_MOTION`
  - `kit/list.ts`: `rowOf(tag, {cls?, attrs?}, ...kids)`, `fileRowOf(attrs, ...kids)`, `rowIcon`, `rowTitle`, `rowWhere`, `right`, `ago`, `fileStatus`, `empty`, `row({icon, title, where?, ago?, status?, cls?, file?, attrs?})`
  - `kit/tile.ts`: `tile({...})`, `tileCard(cls?, ...kids)`, `tileHead`, `tileStatus`, `tileActions`
  - `kit/code.ts`: `diffBlock(cls?, ...lines)`, `diffLine(n, sign, text, kind)`, `diffHunk(text)`, `plusMinus(add, del, bare?)`, `extBadge`, `fileKind`, `readPatch`, `splitPath`, `highlight`
  - `kit/home.ts`: `homeLayout({left, right?, solo?})`, `homeBody()`, `setSolo(el, on)`
- **Rule K3** (`neutrality-audit`, no allowlist). In `src/modules/**/*.ts`, comments stripped: (a) any string/template token (split on whitespace, `.`, `,`, `>`, `+`, `~`) equal to a class the kit CSS defines with prefix `pane-`/`tile-`/`diff-`/`code-`/`file-`/`hl`/`home` (or `solo`, `left-body`) fails; the set is parsed from `src/kit/*.css`, nothing is hard-coded; (b) `card`, `wash`, `view` and bare `home` fail only in class contexts: `class:` / `className:` / `cls:` values, `classList.add|remove|toggle|contains(...)` arguments, `querySelector(All)(...)` strings (so `view("approval")` or `state === "home"` are fine). `left` and `right` are checked the same way (class contexts only); there are zero hits.
- **Empty allowlists.** `ALLOWLIST` is `[]` in `scripts/neutrality-audit.mjs` and `scripts/idle-audit.mjs`; a stale entry would itself fail ("unused ALLOWLIST entry"). `tests/audits.test.ts` (in `npm test`) asserts `const ALLOWLIST = [];` in both scripts and runs both, expecting exit 0 and `allowlisted 0` / `0 not allowlisted`. Adding an exception means changing that test on purpose.
- **Remaining limits.** The Mochi eye shapes and animation presets are a closed set in the engine (modules pick, they cannot add new ones). The island size is fixed and the compact grid holds 4 minis. `build.rs` finds Rust commands by a textual scan (`PREFIXES` + command names), so macro-generated commands are not seen. The happy-dom harness has no layout, so pixel geometry (island height, bot position) is checked by hand. Glob order, `devOnly` bundling and `order` uniqueness are as listed under the recipe.
  K3 is a lexical check and does not see: concatenated or templated class names (`"pane-" + x`, `` `tile-${k}` ``), `setAttribute("class", ...)`, class names held in bare variables, templates spanning several lines, or module CSS (only `.ts` is scanned). One known case: `integrations.css` styles `.diff-line.noted` (the `noted` class is added in `github.ts`). It was not shortened to `.noted` because that drops specificity from 0,2,0 to 0,1,0 and `.diff-line.add` / `.del` in the kit would then win the border colour on a noted added line, so the effect is not identical. Two former allowlist entries were emptied by renaming, not by exception: `drop_target` emit to relay, and the github `.diff-line.noted` JS hit to `.noted`.

## Task holds, ambient pills, adaptive home (0.8.0)

- Focus (0.8.3), two sources in `core/holds.ts`. Implicit focus (`Last`): every view the user leaves (tab change, or the island leaving `expanded`) is stamped lazily with `Date.now()` (no timers); the next reopen within the focus time (`focusMs(settings.compactHideInterval)`) lands on it, unless it is the home view or unknown; The time counts from the last leave, so leaving a tab and then closing counts from the close. Needs no module code. Sticky hold (`api.island.hold(view, opts?: {idleMs?}) => Disposer`, `Holds`): for a running task. Never pins nor opens the island. Same owner+view replaces the earlier hold. No time expiry: every reopen lands on the view until the disposer runs, the module stops, or the user picks the home view; only an explicit `idleMs` expires it (unseen that long). Not persisted across restarts.
- Landing precedence on reopen: explicit open/setView > front request > live sticky hold (most recently seen) > implicit last view > `homeView` hook > home-flagged tab > first tab > empty.
- Actions do not drop focus. Release-on-action is opt-in: a module that wants an action to end its focus calls its hold's disposer in the handler (the plumbing stays; no module does it now). Only the timer holds (ready/running, released when finished or cancelled).
- `Pill.ambient`: always listed (`pills.others()`, board); never hides the status line. In the compact grid it depends on the status line (0.8.4, `State.gridPills` / `State.statusLine`): while a status line is on show (only non-ambient pills can hide one) the ambient pills stay out of the grid; with no line on show (nobody working) every other pill is listed, ambient ones included (the compact grid draws the first 4; the 6 cap is the Início board only). A picked or front pill is never in the grid.
- Kit `setSlim(el, on)` / `.home.slim`: narrow right card (150px) for 1-3 pills; board sets `data-cols` 1 or 2; cap 6.
- Hold rule (0.8.3): hold only for a task that runs on its own (the timer); browsing views rely on the implicit focus. Default focus time is 1 minute. `api.island.reopen()` unfolds a folded/hidden island like a click (no-op when open).
- Home clears focus: when the user selects the home view (`State.defaultView()`), by its header tab or any explicit navigation to it, the core drops the implicit last view and every live hold, since home is the default and going there removes the focus. Automatic landings (a module's `setView(home)`, `setTabs` following the home, a hold-driven reopen) do not clear. Disposers returned earlier stay safe no-ops, and holds taken afterwards work as usual.
- Known limit: the board's automatic default (below) is applied through `board.focus`, which is a user-click hook, so the owning module's focus side effects (Claude's, for instance) may run when the island opens, not only on a real click. Services must do nothing but set the focus while the island is not expanded (Claude's only sets it).

### Board primary

- Default: the first pill owned by the module named in `boardPrimary` (default `claude`). A module that is off or has no pill changes nothing; the existing fallback chain stays.
- A click on a pill in the right-hand list is a user pick. The pick ends when anything else takes the front, or when the island was closed for >= the focus time (the close time is stamped through `api.onVisibility` and judged on the next open; and, 0.8.4, while folded a folded island must not keep the picked pill in front, so ONE `api.timeout` of `api.island.focusMs()` is armed at the fold only while a pick exists, cancelled on open or when the board stops, and on fire puts the default in front; that revert is skipped only when the front pill has news of its own (explicit mood or badge). Since 0.8.5 a focus service must be side-effect free while the island is folded (Claude's `focusPill` only sets the focus then), so the revert never opens it; the same "due" test (`closedAt` + the focus time) is also judged lazily on every visibility change (hover wake, open) in case the timer did not run, and the pick is dropped only once judged; a tiny focus time = back to the default at the fold). The same setting times the core's implicit tab focus (see above); the board's pick is independent of it and unchanged.
- Explicit moods (`alert`, `ask`, `error`, `done`) or a badge on the front pill win over the default.
- Settings section "Início": the provider list comes from the catalog (`MODULE_INFO`, every module but the board), refreshed on each focus/pointerdown of the select; the board names no module. `moduleSettings.save` refuses the core keys `focusHoldMinutes`, `pinnedLine` and `modulesEnabled` (the board declares `modulesEnabled` to read only; the catalog test allows exactly that one for `board`).

## Clima / weather (wave 1, F14)

- Module `weather` (label "Clima", order 15, default off). Folder `src/modules/weather/` and `src-tauri/src/modules/weather/` (prefix `weather_`, no Module impl: nothing runs in the background, so no start/stop).
- Manifest `settingsDefaults`: `weatherPlace` (`null` or `{ name, admin, country, lat, lon }`), `weatherUnits` (`"C"` or `"F"`, Celsius default). Wind is always km/h.
- Commands: `weather_forecast(lat, lon, units)` -> `Forecast { current, hours (next 12 from the current hour), days (5) }`; `weather_search(query)` -> `Place[]` (up to 5). Both gated by `host.require("weather")`; the network calls live in Rust (reqwest, the integrations' 10 s timeout), not in the webview.
- Events: none. Status line: the cached temperature and icon (`☀️ 23°C`) only while the cache belongs to the chosen city and units.
- Cache: in memory, about 10 min (`logic.ts` `CACHE_MS`); a failure is kept for the same time (no retry storm). Fetched only when the Clima view is on screen and the island is expanded, and by the "Atualizar" button. No timers, no listeners, no polling.
- **Glance.** Setting `weatherGlanceEvery` (minutes, `0` = off, default 0; select 15/30/60/120 min). With a value and a city chosen, one scoped `api.timeout`, re-armed after each fire and on `settings-changed`, cancelled on disable/stop, peeks the status line (`api.island.notice`, `peek: true`, 3 s, key `weather-glance`, text `☀️ 23°C`) even when the island is hidden. At fire time a missing cache or one older than 30 min is refreshed first (only with a city); a failed fetch skips the peek silently and the next one is still armed. Network use: only at those intervals when enabled (plus the Clima view and the pin poll above); off = zero idle.
- **View layout (0.11.1).** Height 320. The hour strip (6 cells) and the day strip (5) are CSS grids fitted to the width with `overflow: hidden`: no inner scrollbar. The body keeps `position: relative` with 48 px right padding, and the kit pin button is its direct child (the kit places it in the corner).
- Hosts: `api.open-meteo.com` (forecast) and `geocoding-api.open-meteo.com` (city search) only. No GPS or IP geolocation.
- Privacy: the only data sent is the chosen city's coordinates (forecast) and the text typed in the city search (geocoder). No key, no account.
- Tests: `windows/tests/weather.test.ts` (WMO mapping, rounding, cache rules, labels), `tests/harness/weather.test.ts` (off = nothing; on without the view = no request), Rust unit tests in `src-tauri/src/modules/weather/mod.rs` (parsing, hour window, URL building, coordinate and place validation).
- **View redesign (w2).** Supersedes the 0.11.1 layout note. Same request (fixed host, no key), now `forecast_days=7` and two more `current` fields: `wind_direction_10m` -> `Current.windDir`, `uv_index` -> `Current.uv` (both nullable: a missing one is not an error). The view has a head row (city, read time, "Atualizar", tabs "Agora / 7 dias" in the kit `.seg`; `pin-room`, the kit pin button sits on the card beside the scrolling body) and two tabs: "Agora" = drawn sky (inline SVG, `icons.ts` `SKY`), big temperature, condition, feels-like and today's min/max, four tiles (vento, umidade, chuva = likeliest of the next 12 h, índice UV) and the next 12 hours as one 12-column grid (temperature, rain % and bar), no inner scroll; "7 dias" = one row per day with rain % and a min-max bar on the week's common scale (today marks the temperature now). The island height comes from `logic.ts` `fitHeight` (fixed part sizes): 314 "Agora", 280 "7 dias", 128 for a one-line note (no city, loading, error); never above 320. No animation. Status line, pin poll, glance and settings unchanged. Markup snapshots `tests/harness/__markup__/weather-{nocity,now,week,error}.html`.

## Pausas (`eyecare`, 0.10.0)

Break reminders and screen time per app. Default off, order 17, tab "Pausas".

- **Manifest keys** (`settingsDefaults`): `eyecareInterval` (minutes between reminders, 5..60, `0` = reminders off; default 20), `eyecareKinds` (any of `eyes`, `stretch`, `water`; the reminders rotate through the enabled ones), `eyecareExcluded` (exe names whose time is never counted; default `["lockapp.exe"]`), `eyecareKeepDays` (retention, 1..90; default 30). Rust reads the last two from `Settings.extra`; an app added to the exclusion list is also erased from the stored counters at once.
- **Reminders** (TS). One scoped `api.timeout` for the next reminder, re-armed after each fire; no interval, no polling. On fire it calls `eyecare_checkpoint` -> `{idle, quiet}`. `quiet` (full-screen app, game, presentation, call) = wait: retry in 2 min, nothing counted, the kind rotation does not advance. Idle >= the interval + 5 min = the last round already saw this absence: skipped, not counted. Idle >= 5 min = break taken automatically (`eyecare_break(true)`), no card. Otherwise a pinned `api.island.request` (view `eyecare-break`, no tab, priority 50) opens a card with "Fiz a pausa" (`eyecare_break(true)`) and "Agora não" (`false`); unanswered for 2 min it closes and counts as not taken; Pause or stop closes it without counting. Avatar emote when nothing else is up. A new interval applies from the next wait on. Per-kind intervals were not built.
- **Screen time** (Rust, `src-tauri/src/modules/eyecare`). `core::presence::on_foreground` closes the previous segment at each foreground change and credits it to that exe; a module thread also cuts the open segment every 60 s (`recv_timeout`, woken at once by stop), and each checkpoint cuts it too. From 5 min without input (`GetLastInputInfo`) the whole idle stretch is removed, unless presence is quiet (video, game, call count as present). A segment credits at most 180 s, so sleep/hibernate is not counted. Disk writes at most once a minute, and only when something changed.
- **Commands** (prefix `eyecare_`): `eyecare_checkpoint() -> {idle, quiet}` (camelCase), `eyecare_usage() -> {day: {exe: seconds}}` (view, only while visible), `eyecare_break(taken)`, `eyecare_breaks()`, `eyecare_clear()` ("Apagar dados": memory and file).
- **Core additions** (generic, in `core/presence.rs`): `user_idle_ms()` (ms since last keyboard/mouse input) and `foreground_now()` (the exe in front now). `on_foreground` lost its `dead_code` allow because this module is its first consumer.
- **Privacy.** Only executable file names and whole seconds per local day (`YYYY-MM-DD`) are stored, in `%LOCALAPPDATA%\Coucou\eyecare.json`, for `eyecareKeepDays` days (older days are dropped on write and on start). No window titles, no URLs, no paths, no network. Disk writes happen at most once a minute from the hook, at each checkpoint and at stop. Disabling the module releases the hook subscription (`on_stop`), writes the file once and keeps nothing in memory; the file stays until "Apagar dados".
- **Idle cost.** Disabled: nothing. Enabled: one hook thread shared with other subscribers (0 CPU), one `api.timeout`, and one module thread that wakes once a minute (about 1 tiny wake/min, no I/O unless the counters changed).
- **Midnight.** A segment is credited wholly to the local day on which it closes; one that crosses midnight is not split.
- **Erasing.** "Apagar dados" is in the view and in the settings section (second click confirms). `eyecare_clear` also works while the module is off (it deletes the file). Old days are pruned only while the module runs (start and each write); with the module disabled the file is left as is until the user erases it.
- **Break rounds.** Each round that is answered, expires or is taken automatically calls `eyecare_break(taken)`: one round due, `taken` when the user confirmed or was already away 5 min+. Waiting (quiet), skipped repeats and cards closed by Pause are not rounds. Rust keeps `{days: {day: [due, taken]}, last: unix_ms}` in `%LOCALAPPDATA%\Coucou\eyecare-breaks.json` (counters only, written at each round, pruned to `eyecareKeepDays`, erased by `eyecare_clear`). `eyecare_breaks()` reads it (view only, while visible).
- **View (w2).** Two tabs in a `.seg` control, "Hoje" and "7 dias", switched by click. Hoje: tiles for screen time, breaks taken of due (bar), last break ("há 42 min"), streak (days in a row with a break, counting from yesterday while today has none) and the top 5 apps. 7 dias: tiles for total, average per day with use, breaks, biggest day; one column per day with a dashed average line and `taken/due` under each day; top 4 apps of the week. The island height is computed from fixed part heights (`fitHeight` in `logic.ts`: 212..292 for Hoje, 272 for 7 dias), so nothing is hidden and nothing scrolls. No pin button: the module has no one-line source.

## nowplaying: Tocando agora (0.10.0, F01 + F03)

- **Manifest.** `id nowplaying`, label "Tocando agora", `default: false`, `order: 13`, presets `tudo`, `vitrine`. `settingsDefaults`: `nowplayingDance` (true, Mochi squashes to the music) and `nowplayingSensitivity` (1, clamped 0.5..2). Settings section: switch + range + privacy note.
- **Rust** (`src-tauri/src/modules/nowplaying/`, prefix `nowplaying_`). `session.rs`: one worker thread blocked on a channel; it wakes on the Windows media-session events (current session, media properties, playback info, timeline), never polls, and removes its handlers on stop. `loopback.rs`: WASAPI loopback of the default RENDER device (never a capture/microphone device), 20 ms read loop, 1024-sample Hann window, `analyze.rs` (crate `realfft`) gives 16 log bands 50 Hz..12 kHz.
- **Commands.** `nowplaying_state() -> Track | null`, `nowplaying_control(action: "toggle"|"next"|"prev")`, `nowplaying_capture(on: bool)`.
- **Events.** `nowplaying-state` (Track or null; sent only when something but the position changed, or the position left the line the last report drew), `nowplaying-bands` (`{bands: number[16], level}`, at most 30/s, only while the capture runs and fresh samples arrived).
- **Track.** `appId, app, title, artist, album, playing, canPrev, canNext, canToggle, positionMs, durationMs, at, art`. `positionMs` is valid for the unix ms `at`; the view moves it forward locally (one `api.interval` of 1 s, `whenVisible`, armed only while playing and the tab is open). `durationMs` is null for streams without a length (most browsers): the progress bar is then hidden. `art` is a 96 px JPEG data URL of at most 48 KiB (source read capped at 4 MiB), or null.
- **Capture rule.** The island asks for the loopback (`wantCapture` in `logic.ts`) only while something plays AND Pause is off AND the island is not hidden AND (the dance setting is on OR the tab is open expanded). Any other state sends `nowplaying_capture(false)`: the thread ends within 20 ms and the device is released; `stop()` and the host's stop flag end it too. No packets arrive while nothing renders, so nothing is analysed or emitted then.
- **0.10.1 UX.** No ambient pill any more (it drew a second, mini Mochi in the compact grid): the one Mochi dances through `api.avatar.level`. The card (cover, title, artist, time left "-m:ss") is the source `nowplaying.track` (see "One-line sources"): shown on the compact island when pinned from the Tocando tab (pin button) or right after leaving the tab; paused = dimmed. Older builds showed it always at `BAND.AMBIENT + 2`; that ambient mechanism is gone. The time left needs one `api.interval(1 s, whenVisible)`, armed only while playing, compact (length known) or the open player; none when hidden or paused; no remaining time when the length is unknown. The Tocando view is 200 px tall with 14 px padding, room for the Mochi at `botX`, and a themed vertical scroll (`np-body`) if content exceeds.
- **Core consumers.** `api.avatar.level` (dance), `api.island.notice` with `peek` and `card` (track change, not on first read, not while the tab is open: the same compact card as the source, for the focus time `api.island.focusMs()`, or 3.5 s when any source is pinned, `api.status.anyPinned()`), `api.actions.add` (`Alt+P` tocar/pausar, `Alt+N` próxima faixa), `api.status.source` / `pinned` / `pin` (compact card while a track is known), `api.paused()` / `onPause`.
- **Privacy.** Audio is analysed locally in a 1024-sample window and dropped; it is never stored, logged or sent. Only the render device's loopback is opened, no microphone. Cover art stays in memory as a data URL. No network.
- **Tests.** Rust: `analyze` (edges, silence, tone lands in its band, mono mixing), `session` (position, duration, emit rule, base64, bounded cover, actions), `session` app key/label. TS: `tests/nowplaying.test.ts`; harness `tests/harness/nowplaying.test.ts` (off = nothing; capture follows play state and visibility; stop releases everything).

## Mídia: ferramentas de arquivo (F27)
Extends `media` (order 2) and the drop card of `upload`; no new module, no new manifest key.
- **Contract**: `modules/upload/api.ts` defines `upload.dropAction` (`DropAction`, `matchDropActions`). `media` provides one per tool while it is on; `upload` lists `useAll` that fit the dropped file's extension as chips on the `choose` card. Upload never imports media. The same tools are in the Mídia item menu.
- **Tools**: images (png/jpg/webp/gif): convert, resize 50%/25%, compress, strip metadata, copy to clipboard, OCR (Windows.Media.Ocr, local); PDF: page count and size; video (mp4/mkv/mov/webm/avi): GIF, compress, extract audio (ffmpeg).
- **Results** are written next to the original (`name-comprimido.png`, `name (2).png`...), never overwriting; announced with `api.island.notice`; action "Cancelar ferramenta de mídia em andamento" (Alt+<key> only).
- **Commands** (`media_` prefix): `media_tool_info`, `media_tool_run(op, path, arg)`, `media_tool_cancel(id)`, `media_ffmpeg_status`, `media_ffmpeg_download`. Event `media-tool` `{id, op, state: progress|done|error|cancelled, pct, out, text, msg}`.
- **Threads**: one worker per job via the module spawner, ended when the job ends; cancel flag per job, raised for all on module stop. The webview listens to `media-tool` only while a job is in flight.
- **ffmpeg**: `ffmpeg.exe` on PATH, else `%LOCALAPPDATA%\Coucou\tools\ffmpeg.exe`. Download is opt-in (button in Mídia shows size, source URL and SHA-256 first; starts only on click): pinned gyan.dev 7.1.1 essentials zip (92,234,348 bytes) from github.com/GyanD/codexffmpeg, SHA-256 verified before `tar` extracts only `ffmpeg.exe`.
- **Privacy**: no telemetry; the only network use is that one clicked download. Files are read and written locally; OCR is on-device. Settings: no new keys.
- **Limits**: at most 2 tools at once (else "ocupado"). Image decode, OCR and the download's connect phase cannot be interrupted mid-call (cancel takes effect when they return). An ffmpeg child can outlive a crash of the app (no Job Object; would need the `Win32_System_JobObjects` feature). Sources must be local absolute paths (UNC and `\?\` refused). Lossless WebP "Comprimir" that does not shrink the file saves nothing and says so.

## Calendário (`calendar`, order 16, off by default)

ICS feeds (Google / Outlook secret iCal links, `webcal://` accepted) shown as the **Agenda** tab, plus one reminder notice before the next event.

- **Manifest / settings keys**: `calendarRemindMin` (default 10; 0 = no reminders; max 120), `calendarDaysAhead` (default 7; 1..30). The feed URLs are NOT settings.
- **Secrets**: a feed URL is a secret (it carries a token). It lives only in the Credential Manager (`core/secrets`, owner `calendar`, keys `ics1`..`ics5`, so at most 5 feeds). It is never in settings.json, never sent to the webview (only slot + host, shown as `host/••••••`), never logged; error texts never contain it (reqwest's own messages do, so they are replaced).
- **Rust commands** (`src-tauri/src/modules/calendar`, prefix `calendar_`, all gated by `host.require("calendar")`): `calendar_list() -> [{slot, host}]`, `calendar_add(url) -> {slot, host}` (https or webcal only, <= 1000 chars, no duplicates), `calendar_remove(slot)`, `calendar_fetch(slot, have) -> {notModified, body}`. Fetch: https only (redirects too, max 5), 20 s timeout, 8 MB cap, `If-None-Match` / `If-Modified-Since` from the last answer (memory only, `have` false skips them). No thread, no timer in Rust.
- **Event**: `calendar-changed` (to the island, after add / remove) makes the island refresh at once.
- **Parsing** (TypeScript, pure, `tests/calendar.test.ts`): VEVENT, RRULE (DAILY / WEEKLY / MONTHLY / YEARLY, INTERVAL, COUNT, UNTIL, BYDAY with ordinals, BYMONTHDAY, BYMONTH, WKST), EXDATE, RECURRENCE-ID overrides, STATUS:CANCELLED, all-day (read in the viewer's zone), UTC / floating / TZID (IANA, common Windows names, VTIMEZONE onsets as a fallback). Recurrence is expanded in the event's own wall clock, so 09:00 stays 09:00 across DST. Not supported: BYSETPOS, BYWEEKNO, BYYEARDAY, RDATE, HOURLY or finer, and YEARLY with an ordinal BYDAY but no BYMONTH ("20th Monday"). DTSTART is always the first occurrence. Expansion is cheap for old DTSTARTs: it jumps to the window (no COUNT) or counts with plain arithmetic (COUNT). Sub-components such as VALARM are ignored. Fetch: no Referer is sent on redirects and the 8 MB cap is enforced while reading.
- **Zero idle**: nothing while off. Refresh only when the island wakes (and the last one is older than 15 min), via one `api.interval(15 min, {whenVisible:true})`, or on the "Atualizar" click / a change in Settings. The reminder is ONE `api.timeout` for the next event (`start - calendarRemindMin`), re-armed after it fires, after a refresh and on wake; no polling. The 30 s countdown repaint (`api.interval` whenVisible) exists only while the Agenda view is open.
- **Service** `calendar.source` (types in `calendar/api.ts`): a module that has events of its own provides `() => Promise<CalendarSourceEvent[]>`; the calendar merges every provider (`api.useAll`) on refresh and imports none. No module provides it yet (the Cal.com source is not wired: its bookings are polled in Rust inside `integrations`, which this module must not edit).
- **Privacy**: network only to the host(s) the user pasted, only while the module is on and the island visible (or on a click). Events stay in memory; nothing is written to disk.

## sysmon (Sistema, order 14, default off, Rust prefix `sysmon_`)

CPU, memory, disk, network, GPU and temperatures (no fans). Tab "Sistema".

- **Manifest / settings keys**: `sysmonShow` (object of booleans: cpu, ram, gpu, disk, net, temp; an old `top` key is ignored), `sysmonAlerts` (false), `sysmonCpuMax` 90, `sysmonRamMax` 90, `sysmonDiskMax` 95, `sysmonTempMax` 85, `sysmonLhm` (opt-in, false), `sysmonLhmPort` 8085, `machineKeys`: `sysmonLhm`, `sysmonLhmPort`. Presets: tudo, vitrine.
- **Sampling**: only while the view is open and the island visible (`api.interval` whenVisible; leaving the view or hiding the island calls `sysmon_release`, which drops the Rust sampler). Sources: GetSystemTimes, GlobalMemoryStatusEx, GetIfTable2, PDH (GPU Engine, GPU Adapter Memory, PhysicalDisk), `IOCTL_STORAGE_QUERY_PROPERTY` (StorageDeviceTemperatureProperty) for NVMe/SATA temperature. No vendor SDK, no driver, no admin, no process enumeration.
- **View**: tiles for CPU, memory and GPU (value plus a sparkline of the last 30 samples, kept in memory only while the view is open), disk (activity, one bar per fixed drive) and network rows, temperature chips coloured by `sysmonTempMax` (hot at the limit, warm from 20 °C under it), the LibreHardwareMonitor opt-in note when no CPU reading. Height fits the shown sections (`fitHeight`, via `ViewHost.height` + `ctx.onResize()`, 160..320) from the real box model (chrome 56 = content padding 18, header 34, card border 2; body padding 14 top/bottom, 84 left for Mochi, 48 right for the pin button, which is absolute at the top right): with temperatures off nothing scrolls; with them on the island keeps that same height (never taller) and the body scrolls; only when temperatures are the sole section is it sized to them. Only CSS transitions, no running animation.
- **Alerts** (opt-in): while `sysmonAlerts` is on and Pause is off, one `sysmon_alert_probe` every 15 s (CPU via GetSystemTimes plus either memory or, every 4th call, the system drive). A value must stay over its limit for 2 checks; then 10 min quiet. Raised with `api.island.notice` at `BAND.NOTICE` (60), `peek: true`, keyed per alert. The temperature alert uses the last reading the open view saw (no probe of its own); the view clears it when it is left or the island hides, so a frozen value never re-fires.
- **Pinned line** (`sysmon.usage`, "Uso do PC", click opens Sistema; pin button in the view): text `CPU 53% · RAM 38% · GPU 36%` (only the metrics enabled in `sysmonShow` and readable; GPU omitted when unavailable). The open view publishes this line from each of its own samples, pinned or not, so after leaving the view the core's last-opened line shows it for the focus time (frozen at the last known value; nothing polls after the view closes unless pinned). While pinned and the island visible, one `api.interval(…, 4000, { whenVisible: true })` calls `sysmon_quick` (GetSystemTimes + GlobalMemoryStatusEx + one PDH collect of the GPU Engine counter on a single query kept only while that poll runs: opened on `fresh`, closed by `sysmon_quick_stop` on unpin, hide, disable or stop; no sampler); disposed when unpinned, hidden, disabled or stopped. No text animation on the line or the view. A failed read sets `null` (the core releases the pin after 5 min). No warm tone: the StatusLine has no colour field.
- **Commands**: `sysmon_sample`, `sysmon_release`, `sysmon_alert_probe`, `sysmon_quick`, `sysmon_quick_stop`, `sysmon_lhm_info`, `sysmon_lhm_read`, `sysmon_lhm_install`, `sysmon_lhm_open`. All gated by `ModuleHost::require("sysmon")` except `sysmon_release` and `sysmon_quick_stop`. No events.
- **CPU temperature (optional)**: needs a kernel driver, so it comes from LibreHardwareMonitor. If `sysmonLhm` is on and LHM runs with its web server on `127.0.0.1:<port>`, `data.json` is read (loopback only, 1.5 s timeout). Otherwise the view offers "Baixar LibreHardwareMonitor": pinned v0.9.6, `LibreHardwareMonitor.zip`, 6 632 626 bytes, SHA-256 hard-coded in `lhm.rs` (also shown by GitHub for the asset). Size and source host are shown before the click; size and hash are checked on the downloaded file BEFORE extraction (mismatch aborts, nothing extracted); extraction refuses any path leaving the folder; result under `%LOCALAPPDATA%\Coucou\tools\LibreHardwareMonitor-0.9.6\`. "Abrir" starts it with ShellExecute; its own manifest triggers UAC. Coucou never elevates and never touches the driver. Bumping the version means changing URL, SIZE, SHA256 and VERSION together.
- **Privacy**: no data leaves the machine except the opt-in LibreHardwareMonitor download (github.com), and loopback reads of LHM. Nothing is stored beyond the settings keys above.
- **Crate added**: `zip` 2 (deflate only) for the pinned archive.

## board W2: `actions.all`, "Último" chip; hotkey opens the home

- **Core (neutral)**: `api.actions.all(): readonly ActionInfo[]` (`{key, title, owner, keyHint?}` of every action allowed now, any owner; never the `ActionDef`, so no module's `run` closure leaks). A stopped module's actions vanish from `all()`. Reader: `board` (the chip). Actions are run by `Alt+<key>`, and (0.13, reader: voice) by `api.actions.run(key)`; there is no palette, no `actions.search`.
- **Board home card**: no buttons. The card is clickable as a whole when the pill's `BoardCard` has `open`, or `target: true` (then the click calls `pillOpen` for that pill). `BoardCard.back`, the flip, the `utilities` view and the "Abrir Utilidades" action are gone.
- **"Último" chip**: in the home's right column, the title of `last.key` (memory only; cleared when that action disappears). Nothing sets `last.key` today.
- **Hotkey** (`paletteHotkey`, Ctrl+Alt+K, setting name kept for compatibility; label "Atalho para abrir a ilha"): event `palette` opens the island expanded on `State.defaultView()` and gives it the keyboard (`island.openFromHotkey`; a waiting pinned request is brought back instead). While it is open that way: Left/Right (and Ctrl+Tab / Ctrl+Shift+Tab, always) move between tabs, Enter clicks the `.opens` card of the view, Esc folds. The keyboard flag ends when the island leaves `expanded`.
- **Idle**: no timers. Tests: `tests/harness/board-w2.test.ts`, `tests/harness/hotkey.test.ts`; markup snapshots `board-*` and `claude-board-*` updated.

## aistats (Estatísticas de IA, order 20, default off, Rust prefix `aistats_`)

Token counters from the local logs of Claude Code and Codex. Tab "Estatísticas de IA".

- **Manifest / settings keys**: `aistatsKeepDays` (default 90, 1..365). Presets: tudo, vitrine. The long-turn alert (`aistatsLongTurnMin`) is not implemented.
- **Zero idle**: no watcher, no timer, no thread. Off: nothing. On: nothing until the view opens; the view then calls `aistats_refresh`, which reads only the bytes added since the last call (per file size, mtime and offset), for at most 2 s per call. The view repeats the call while `more` is true and the view is still up. "Atualizar" does one more.
- **Sources**: Claude `<CLAUDE_CONFIG_DIR or ~/.claude>/projects/**/*.jsonl` (assistant `message.usage`; repeated lines deduped on `message.id` + `requestId`), Codex `<CODEX_HOME or ~/.codex>/sessions/**/*.jsonl` (`token_count` cumulative totals turned into deltas; model from `turn_context`). It does not read the `claudeConfigDir` setting of the claude module. Both formats are undocumented, so unparseable lines are skipped.
- **Index**: `%LOCALAPPDATA%\Coucou\aistats.json`, written atomically after each refresh; days older than `aistatsKeepDays` are pruned on every write.
- **Commands** (all return/accept no paths): `aistats_refresh() -> Summary` and `aistats_summary() -> Summary` (both gated by `host.require("aistats")`), `aistats_clear()` (works while off; deletes only our index, never the logs). `Summary`: `days` (the last 30 local days with usage, oldest first; each `{day, tok, models: {id: Totals}, projects: {name: tokens}}`), `approx`, `more`. `Totals` carries `req` (requests: one per deduped Claude assistant message, one per growing Codex `token_count`; `serde(default)`, so days indexed before it read 0 and the view says "parcial").
- **Privacy**: only numbers, model ids, day keys and project folder base names are stored. No prompt, answer, tool input, full path, `cwd`, user id or e-mail. Nothing leaves the machine.
- **Cost estimate** (`logic.ts`): per-family price table dated in the UI as "estimativa"; an unknown model has no cost (null), not zero, and the total is flagged "parcial".
- **View**: head with the period, "lendo o histórico…" while `more`, "Atualizar" and the tabs Hoje / 7 dias / 30 dias (sums done in `logic.ts` from the days). Tiles: Entrada, Saída, Custo est., Pedidos, Cache (cache read / prompt). Hoje: Modelos | Projetos (4 rows each, the rest counted as "+N outros"); 7 / 30 dias: daily chart (Claude amber / Codex cyan stacked, dashed average of the days with use) | Modelos | Projetos. Foot: Claude / Codex split (provider inferred from the model id) and the quiet cost note (+ "números aproximados" when `approx`). Height from fixed part sizes (`fitHeight`, at most 298), nothing animates. Markup snapshots `aistats-today`, `aistats-week`, `aistats-month`.
- **Limits**: a log that shrinks is read again from the start and the view says the numbers are approximate (old tokens cannot be subtracted). Codex tokens are not split by project. A same-size, same-second rewrite of a log is not noticed.

## planusage (Uso do plano, order 19, default off, Rust prefix `planusage_`)

Codex 5 h / weekly limits from local files, and (opt-in) Claude's 5 h / 7 d through the network. Tab "Uso do plano", pinnable one-line source `plan`.

- **Manifest / settings keys**: `planusageClaudeNet` (default false). Presets: dev, tudo.
- **Codex (no network)**: the newest `rollout-*.jsonl` of the last 7 day folders of `%CODEX_HOME%` (else `~/.codex`)`/sessions` is read once at start; then one `core/fswatch` watch (recursive, 2 s debounce) re-reads the 64 KiB tail of the newest changed `.jsonl`. Only `payload.rate_limits` of the last `token_count` line is read (`session_meta` is never parsed). Labels from `window_minutes`: 300 = "5 h", 10080 = "semana", else "N min"; `resets_at` seconds become ms. No sessions folder: "Codex não encontrado" and no watch. A window past its reset shows "–".
- **Claude (network, opt-in, high risk)**: `GET https://api.anthropic.com/api/oauth/usage` is undocumented and may change or stop. Bearer = `claudeAiOauth.accessToken` of `%CLAUDE_CONFIG_DIR%` (else `~/.claude`)`/.credentials.json`, read per request and held on the stack: never stored, logged, sent to the webview or put in an error (reqwest errors become fixed pt-BR texts). The token is NEVER refreshed (that would rotate the CLI's credentials); expired or 401/403 shows "Abra o Claude Code para renovar o login". Fixed host, https, no redirects, 10 s timeout, 64 KiB body cap. Both known response shapes (`five_hour`/`seven_day`, `limits[]`) are parsed; anything else is an error. Result and error are cached 5 minutes in Rust.
- **Fetch policy**: only while the Uso do plano view is open (one `api.interval` of 5 min, `whenVisible`, armed by the view) or on "Atualizar", and only with `planusageClaudeNet` on. Nothing in the background, nothing when unpinned and closed.
- **Commands** (gated by `require("planusage")`): `planusage_get() -> AgentUsage[]` (Codex, cached), `planusage_claude() -> AgentUsage` (errors if the key is off). Event `planusage-changed` (to the island, `AgentUsage[]`) only when the Codex numbers changed.
- **Service** `agents.usage` (types in `agents/api.ts`, imported as types only): provided here; returns cached numbers only (Claude's entry only while the key is on) and never fetches; the network is reached only from the open view or "Atualizar".
- **Notice**: at >= 90 % of a window, once per window reset (`plan-<agent>-<label>`). The "already announced" map is memory-only: it repeats after a restart.
- **Idle**: off = nothing. On with Codex = one fswatch thread parked in the kernel (a busy session fires at most every 2-8 s). No timer in Rust.
- **Privacy**: `docs/privacy.html` section Network lists the opt-in. Settings text says it uses the internet, reads Claude Code's login token and that the endpoint is unofficial.

## claude, wave 2 (F33 / F34 / F35)

- **F33**: every hook event may carry `permission_mode`, `effort.level` and (SessionStart) `model`; the session keeps the last seen (`ClaudeSession.mode/effort/model`, null until heard). The finished card shows chips (mode in pt-BR, effort, short model) and the answer as Markdown through `views/markdown.ts`: text nodes only, no raw HTML, links shown but never followed, no remote loads; clamped to 72 px and scrolls. While a turn is working, the board card shows the last <= 6 non-hunk lines of an edit made less than 4 s ago (kit `diffBlock`/`diffLine`); redrawn on events only, no timer. No new settings keys.
- **F34**: `claude_open_terminal(path, wslDistro, terminalPids, title?, cwd?)`. After the existing window focus, if the window class is `CASCADIA_HOSTING_WINDOW_CLASS` (Windows Terminal), UI Automation finds `TabItem` descendants and `SelectionItemPattern.Select()` picks the first tab whose name contains the session title, else the cwd folder name (case-insensitive). Read plus Select only, never keystrokes; runs on the click's thread with 300 ms UIA connection/transaction timeouts; any failure leaves the plain window focus. Limit: a tab's name is its title, which a shell or prompt can override; an elevated terminal cannot be reached. No spawned thread (idle-audit).
- **F35**: a session whose `entrypoint` contains `desktop` shows a "Desktop" chip and its "Abrir Claude" button calls `claude_open_app` (already so). No `--entry` flag and no exe change. NOT verified at runtime: that Desktop sends hooks, that `entrypoint` contains `desktop`, and that a PermissionRequest answered on the island is honoured by Desktop. If the last fails, call `approvalDecline` for `client === "desktop"` in `hooks.ts` and record it here. The approval path is untouched: nothing is auto-approved.

## Agentes (`agents`, order 18, default off, Rust prefix `agents_`)

Pills, notices and (where a blocking hook exists) an approval card for Codex, Cursor, Gemini CLI, Copilot CLI and OpenCode. Details for hook authors: `docs/AGENTS.md`.

- **Manifest / settings keys**: `agentsApprove` (false), `agentsNotify` (false). Presets: dev, tudo.
- **Channel**: `agents` on the shared relay (`core/relay`). The module subscribes at start (after `relay::ensure_client_exe`); the hook exe is told the dialect with `--format <id>` (codex, gemini, cursor, copilot, opencode; none = claude, unchanged). A message waits only when `coucou_wait` is true, which the exe sets only for a blocking event. Rust drops an unknown `coucou_agent` and declines any request of an agent whose `blocking` is false.
- **Rust** (`src-tauri/src/modules/agents`): `catalog.rs` (the only place agent facts live), `install.rs` (pure merge/unmerge plus preview/apply on `core::cfgfile`), `mod.rs`. Commands, all gated by `host.require("agents")`: `agents_list`, `agents_preview(agent, install)`, `agents_apply(agent, install, fingerprint)`, `agents_ack`, `agents_decline`, `agents_decide(request_id, word)`. `word` must be exactly `allow` or `deny`; anything else declines. Event to the island: `agents-hook`.
- **Install**: user-level files only (Codex `hooks.json`, Gemini `settings.json`, Cursor `hooks.json`: merged key by key, foreign hooks kept; Copilot `hooks/coucou.json` and OpenCode `plugins/coucou.js`: files entirely ours). Always preview (diff + backup path + fingerprint), then an explicit click; a file that changed in between, or that is not valid JSON, is refused. The command holds only the exe path (8.3 form of its folder when it needs quoting) and fixed flags.
- **Approval**: Codex (`PermissionRequest`) and Cursor (`beforeShellExecution`) only, only while `agentsApprove` is on. Card `agents-approval` at request priority 95, pinned (under Claude's 100, over questions at 90). The exe answers Cursor with `{"continue":true,"permission":"ask"}` on every path without a decision (Coucou closed, no pipe, bad stdin, timeout, decline). Gemini, Copilot and OpenCode only observe. Nothing is approved without a click or the Y/N key on the card.
- **Pills** `agent_<id>`: removed 5.2 s after a turn ends. Services provided: `agents.list` (`AgentInfo[]`), `board.card`, `board.pill`, `board.focus` for the owned pills.
- **Idle**: off = nothing. On = one relay subscription, no thread, no timer, no file watcher. Detection runs only when the settings section opens.

## github, wave 3 (F44, extends `integrations`)

- **Revisões pedidas a você**: `PROFILE_QUERY` gains a root-level `reviews: search(query: "is:pr is:open archived:false user-review-requested:@me", type: ISSUE, first: 10)` (about 1 GraphQL point per scheduled refresh; no new request, command or prefix). `Snapshot` carries `reviews: ReviewAsk[]` (number, title, url, repo, author, at, draft) and `reviewsTotal`. The panel shows a "Revisões pedidas a você" block (up to 5 rows plus "+N", hidden when none) above the recent activity; a row opens the pull request sheet that `github_detail` already serves. A request newer than the last one seen gives pill news "Revisão pedida: <repo>#<n>", once; the first refresh only learns (`asked`, like `came_in`). Muted projects give no news. The seen marker is memory-only. Limit: it keys on the pull request's creation time, so a review re-requested on an old pull request is not news.
- **CI por branch**: `PROJECT_QUERY` (on click only, cached 60 s) gains `refs(refPrefix: "refs/heads/", first: 6, orderBy: TAG_COMMIT_DATE DESC)` with each tip's `statusCheckRollup.state`. `Project.branches: BranchCi[]` (name, at, state = success | failure | pending | none). A token that refuses `statusCheckRollup` adds `"branches"` to `missing` (the one entry that is not a GitHub permission name) and the sheet says "sem permissão para CI por branch". Limit: it shows commit statuses and check runs of the branch tip, not Actions runs filtered by branch.
- **Grade**: unchanged (it already shipped). `API_VERSION` unchanged.
- **Idle**: unchanged; the branch list is fetched on click only.
- **NOT verified live**: that `user-review-requested:@me` returns direct requests under advanced issue search (if it returns nothing, fall back to `review-requested:<login>` using the login of the same refresh); that a fine-grained token's refusal on private repos has the `statusCheckRollup` path `refused()` looks for; that `TAG_COMMIT_DATE` orders branches by tip date.

## crypto (Cripto, order 21, default off, Rust prefix `crypto_`)

Prices of chosen coins; portfolio value from Coinbase and OKX through READ-ONLY keys plus pasted public wallets (BTC, ETH native, SOL). Tab "Cripto", pinnable one-line source `price` ("Preços cripto", `BTC R$ 612.340 · ETH R$ 21.300`).

- **Manifest / settings keys**: `cryptoCoins` (["BTC","ETH"], max 8), `cryptoFiat` (BRL | USD | EUR), `cryptoOkxRegion` (www | us | eea), `cryptoHideTotal` (true: total, amounts and values blurred until hover/focus). Presets: tudo, vitrine.
- **Secrets** (`core::secrets`, owner `crypto`, own allowlist in `crypto/mod.rs`): `coinbase-name`, `coinbase-pem`, `okx-key`, `okx-secret`, `okx-pass`, `wallet1`..`wallet8` (`"btc:<addr>"`). Never in settings.json, never returned to the webview (`crypto_status` returns only booleans, `crypto_wallets` only a shortened address), never in logs or errors. Read per request, held on the stack.
- **Read-only gate**: `crypto_connect` calls Coinbase `GET /api/v3/brokerage/key_permissions` (needs `can_view`, refuses `can_trade` or `can_transfer`, a missing field is a refusal) or OKX `GET /api/v5/account/config` (`perm` must be exactly `read_only`; comma lists with anything else are refused) BEFORE storing. A refused or unverifiable key stores nothing.
- **Network** (`net.rs`, the only door): https, host allowlist (`api.coinbase.com`, `www|us|eea.okx.com`, `mempool.space`, `ethereum-rpc.publicnode.com`, `api.mainnet-beta.solana.com`), no redirects, no custom port, 10 s, 256 KiB cap, reqwest errors replaced by fixed pt-BR text. GET only, plus POST JSON-RPC limited to `eth_getBalance` and `getBalance`. No order, transfer or withdraw endpoint exists.
- **Signing**: Coinbase CDP JWT ES256 (`p256`, features `ecdsa pem std`; SEC1 `EC PRIVATE KEY` PEM, `\n` escapes accepted), fresh per request, `exp = nbf + 120`, nonce from std `RandomState` + clock. OKX `base64(HMAC-SHA256(secret, ts + METHOD + path + body))` with `hmac`/`sha2` already present; base64 is hand-written (RFC 4648 vectors tested).
- **Commands**: `crypto_prices`, `crypto_portfolio` (2-min cache, per fiat), `crypto_connect`, `crypto_status`, `crypto_wallets`, `crypto_wallet_add` are gated by `require("crypto")`. `crypto_disconnect` and `crypto_wallet_remove` work while the module is off. Prices cached 60 s in Rust (failures too). `crypto_prices` also returns `change24h` (percent) from the public `GET api.coinbase.com/api/v3/brokerage/market/products/{COIN}-{FIAT}` (`price_percentage_change_24h`; same allowlisted host, no key). That endpoint has no BRL pairs, so BRL falls back to the `-USD` pair (the coin's own move); with neither, `change24h` is null and the view shows the change since the session's first reading. No `Module` impl: no thread, no timer.
- **Fetch policy / idle**: off = nothing. On = nothing unless the view is open (prices + portfolio once, then cache hits, "Atualizar" forces) or the line is pinned (one `api.interval` of 60 s, `whenVisible`, plus one fetch at start).
- **Partial totals**: a failing source or an unpriced asset marks the total "parcial". Wallet addresses are validated by charset and length only (no checksum).
- **Not verified live**: no real Coinbase or OKX key was used. The OKX `perm` string, the Coinbase accounts / key_permissions shapes and JWT acceptance come from docs and unit tests only; mempool.space, publicnode and Solana RPC were not called. Manual checks: a View/Read key shows balances; a Trade key is refused and `cmdkey /list` shows no `crypto-*` entry.
- **Privacy**: `docs/privacy.html` section Network.

## voz, wave 3 (F42 / F38 / F41)

`voice` no longer `requires` claude and is out of the Claude group (manifest end state: `voiceHotkey`, `voiceEngine`, `voiceLanguage`; Flow and assistant keys arrive with F38 / F41). Without the claude module the review card offers "Copiar" (clipboard) where it offers "Enviar" with it; `requires_follow_claude` (host.rs) and `resolvers.test.ts` use `upload` as the "requires" example now.

- **F42, engine** (`voiceEngine`: `whistle` default | `whisper`; `voiceLanguage`: `auto|pt|en|es|fr|de|it`, whisper only). Rust reads both only in `modules/voice/cfg.rs` (an unknown value falls back to `whistle` / `auto`). `Voice::start/apply` copy them into the module (`voice::configure`).
- **whisper.cpp offline** (`modules/voice/whisper.rs`): `whisper-cli.exe` from build tag `b5454` (`whisper-bin-x64.zip`, 8 928 640 bytes, sha256 `6ba69e34...6ccb`) and model `ggml-base-q5_1.bin` (59 707 625 bytes, sha256 `422f1ae4...8898`, Hugging Face revision `5359861c739e955e79d9a303bcbc70fb988958b1`). Both fetched only by `voice_download_whisper` (a click in Settings, which shows host, size and SHA-256 first): https only, redirects capped, size cap, SHA-256 while streaming, `.part` then rename, the zip extracted through `core/archive.rs` to `%LOCALAPPDATA%\Coucou\voice\whisper\bin` (the zip keeps its files under `Release/`). `voice_model_status` gains `whisperReady`. Run as a child process on a temp WAV (`-m -f -l -nt -np -t`, language through an allowlist, `min(4, cores)` threads), no window, killed on timeout or module stop; stdout is the text (`parse_stdout` drops empty lines and `[...]` / `(...)` markers). Verified on the pinned build with a short clip.
- **Live caption: not built.** `whisper-cli` has no streaming without SDL (`whisper-stream`); the card shows the final text only.
- **`core/archive.rs`** (neutral): `hex`, `sha256_file`, `extract_zip` (enclosed names, entry and size caps), moved unchanged from `modules/sysmon/lhm.rs`, which re-exports the two it uses. Modules never call each other.
- **Privacy**: Settings text and `docs/privacy.html` say everything runs on the PC and the only network use is the clicked download (github.com, huggingface.co).
- **Not verified here**: a real microphone take through whisper in pt-BR (only the CLI on a synthetic clip), the download over the app's own HTTP client.

### F38 Flow (dictate into any app)

- **Settings**: `voiceFlowEnabled` (default false). The low-level keyboard hook (`modules/voice/flow.rs`) exists only while `voice` is on AND this is true: `Voice::start/apply` call `flow::set`, `stop` removes it (one thread in `GetMessageW`, spawned through `ctx.spawn`).
- **Keys**: Right Ctrl held 250 ms or more records while held; release transcribes and pastes. Double tap (two taps under 200 ms, the second pressed within 350 ms of the first release) = hands-free, the next tap ends it. Esc cancels and is swallowed only while a Flow take records. Any other key while Right Ctrl is down is a chord: abort silently. Right Ctrl is never swallowed. Cap 2 min per take. The state machine is pure (`Tap::step`).
- **Hook rules**: reads only the key code, the injected flag and the time; ignores injected keys (our own `SendInput`); posts a small event to its own queue and returns at once; never stores or logs a key.
- **Paste**: only if `GetForegroundWindow()` equals the window recorded at start, else the text goes to the voice card (`voice-text`) and `voice-flow {state:"moved"}`. Clipboard: previous `CF_UNICODETEXT` saved, text set together with `ExcludeClipboardContentFromMonitorProcessing`, Ctrl+V by `SendInput`, ~150 ms later the old text is restored if nothing else wrote meanwhile. `shortcut: only text is restored; a copied image or file list is lost`.
- **Events**: `voice-flow {state: listening|transcribing|pasted|moved|error|idle, chars, message}` drives the status line ("ditando…") and the avatar meter (`voice-level`); the listener exists only while the setting is on. Flow never opens the card or takes focus (errors do show the card).
- **Limits**: SendInput into an elevated window fails silently and cannot be detected (the Settings text says so); antivirus heuristics may flag keyboard hooks; clipboard managers that ignore the exclusion format may still see the text.
- **Not verified here**: Flow in Notepad, Chrome, VS Code and Windows Terminal; an elevated target; Win+V history; the idle measure with Flow on (`idle-measure.ps1`, delta < 10 ms).

### F41 Assistant by key

- **Core (neutral, reader = voice, same release)**: `api.actions.run(key): boolean` runs an allowed action by its stamped key (a throw goes to `island.error`; false when unknown, or when the action's module is stopped or its `when` says no) and `ActionInfo.keywords` carries the action's keywords. Both are read only by voice. They replace the old "no `actions.run`" line of board W2; actions are still never run by a palette.
- **Settings**: `voiceAssistHotkey` (default `""` = off; suggested `Ctrl+Alt+Space`) registers a second hotkey `voice-assist` ("Assistente de voz"); `voiceSpeak` (default false). Rust reads the hotkey in `cfg.rs`; `voiceSpeak` is read by the island only.
- **Flow**: the hotkey emits `voice-assist-hotkey`; the island calls `voice_start(mode="assist")` (the card shows the take as usual); `voice-text {text, language, mode}` has `mode: "assist" | "card"`. `logic.ts` `match(text, actions)`: lowercase, no accents, drops "por favor", "ok coucou" and glue words; score = share of the spoken words found in title + keywords; runs only a best score >= 0.6 that leads the runner-up by >= 0.15 (a tie runs nothing). Match: `api.actions.run(key)` and a notice "Feito: <título>". No match: the voice card in review with the text ("Enviar" when the claude module is on, else "Copiar"). A plain take (`mode` card) never runs an action.
- **`voiceSpeak`**: `voice_speak(text)` (gated by `require("voice")`, 200 characters at most) speaks the confirmation with SAPI `ISpVoice` and the system default voice on a `ctx.spawn` thread (COM MTA); it stops when the module stops.
- **Not built**: wake word (user decision); spoken answers to questions (`shortcut: actions only, add a "voice.answer" service when a second module asks for it`); app launching or shell (nothing outside registered actions).
- **Commands / events (voice)**: `voice_start(mode?)`, `voice_speak`, `voice_download_model`; `voice-flow`, `voice-assist-hotkey`, `voice-text.mode`.
- **Not verified here**: a real assistant take by microphone ("próxima faixa" running the nowplaying `Alt+N` action), SAPI speech output, the hotkey registering on the user's layout.

## voz, Parakeet + Notetaker (replaces F42's engines)

- **Engine** (`modules/voice/engine.rs`): Whistle and whisper.cpp are gone (`voiceEngine`, `voiceLanguage` dropped; their files are deleted once Parakeet is in). sherpa-onnx v2.0.3 `win-x64-shared-MD-Release-no-tts.tar.bz2` (github.com, size + SHA-256 pinned) is unpacked with Windows' own `tar.exe`; only `sherpa-onnx-offline.exe`, `sherpa-onnx-offline-speaker-diarization.exe` and `onnxruntime.dll` are kept, each hashed before every run. Models from huggingface.co at pinned revisions (upstream's): Parakeet TDT 0.6B v3 int8, pyannote segmentation 3.0, 3D-Speaker CAM++. A run is a child process per take (~1.5 s model load, ~20x real time on CPU): nothing stays in memory between takes (user decision; upstream links sherpa-onnx in). Half a second of silence goes before each piece so Parakeet keeps the spoken language; takes over 28 s are cut at their quietest point.
- **Silence while you speak** (`hush.rs`, `voiceHush`, default on): other apps' mixer sessions are muted while the microphone is open (not Coucou's own process tree, not one the user muted) and given back after; the muted ids live in `voice\hushed.json` until then, so a crash is undone at the next module start. Never during a Notetaker recording.
- **Assistant**: `voiceAssistHotkey` now defaults to `Ctrl+Alt+Space`. No wake word (user decision).
- **Notetaker** (`notes`, TS-only module, `requires: ["voice"]`; Rust in `modules/voice/notes.rs`): `notes_start|stop|list|open|folder_open|retry`, event `notes-state`. Mic (16 kHz mono, Windows converts) and WASAPI loopback of the default output (mix format, downmixed and resampled here) are written as two growing WAVs; the mic is the clock and the PC side is padded with silence when nothing plays. Processing: diarizer on the PC side (else energy spans as "Outros"), energy spans on the mic as "Você", pieces of 28 s at most through Parakeet in batches of 80 files, lines merged, then a sealed `claude -p` (`--tools "" --setting-sources "" --strict-mcp-config --no-session-persistence`, `COUCOU_INTERNAL=1`, empty work dir) writes title, summary, key points and to-dos as JSON. Markdown in `Documents\Coucou\Notas`; the WAVs are deleted only once it is written. Hotkey `notesHotkey` (default `Ctrl+Alt+N`) only while `notes` is on. Auto-stop: 15 min of silence or 4 h.
- **Not built**: live transcript while recording, echo cancelling (headphones advised), custom dictation key, upstream Flow's dictionary/snippets/clean-up.
- **Verified here**: the real CLI on synthetic pt-BR/en clips (download unpack, transcription, diarization of two voices, Claude's summary) and a 5 s real capture of mic + loopback. Not verified: a real call through the island, an exclusive-mode output device.

## TLS roots (reqwest, all modules)

- reqwest uses `rustls-tls-native-roots`: the app now trusts every CA installed in the Windows certificate store, including ones added by antivirus or corporate proxies (TLS inspection). Pinned downloads still check size + SHA-256, and secrets-bearing calls keep their host allowlists.
