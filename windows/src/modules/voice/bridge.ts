import { command, commandOrThrow } from "../../kit/tauri";


export const VoiceBridge = {
  voiceStart: (mode?: "assist") => commandOrThrow<void>("voice_start", { mode }),
  voiceSpeak: (text: string) => command<void>("voice_speak", { text }),
  voiceAgent: (text: string) => commandOrThrow<void>("voice_agent", { text }),
  voiceStop: () => command<void>("voice_stop"),
  voiceCancel: () => command<void>("voice_cancel"),
  voiceModelStatus: () => command<VoiceStatus>("voice_model_status"),
  voiceDownloadModel: () => commandOrThrow<void>("voice_download_model"),
};

export interface VoiceStatus { ready: boolean; diarizerReady: boolean; downloadMb: number; listening: boolean; hotkeyError: string }
