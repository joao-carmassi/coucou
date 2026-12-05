import { command, commandOrThrow } from "../../kit/tauri";

export type NoteStatus = "recording" | "processing" | "ready" | "failed";

export interface NoteRow {
  id: string;
  title: string;
  start: number;
  end: number | null;
  status: NoteStatus;
  error: string | null;
  todos: number;
  hasMarkdown: boolean;
}

/** `notes-state`: a recording started or ended, a step of the processing, a note written or failed. */
export interface NoteState { id?: string; status: NoteStatus; step?: string; start?: number; error?: string | null }

export const NotesBridge = {
  start: () => commandOrThrow<string>("notes_start"),
  stop: () => command<void>("notes_stop"),
  list: () => command<NoteRow[]>("notes_list"),
  open: (id: string) => commandOrThrow<void>("notes_open", { id }),
  openFolder: () => command<void>("notes_folder_open"),
  retry: (id: string) => commandOrThrow<void>("notes_retry", { id }),
};
