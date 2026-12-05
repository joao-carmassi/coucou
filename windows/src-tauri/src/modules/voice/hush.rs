// Silence while you speak (Settings → Voz → "Silenciar outros apps"): the other apps' sound (a video, music, a
// call) is muted in the Windows mixer from the moment the microphone opens until the take ends, so nothing
// playing gets in the way of your voice. Coucou's own sessions (and its webviews') are left alone, a session the
// user had already muted stays theirs, and only the sessions Coucou muted get their sound back. Their ids are kept
// on disk until then, so a Coucou that quit mid-take gives the sound back at the next start.
// Ported from upstream Coucou (flow/hush.rs). Never used by the Notetaker: it records what the PC plays.

use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};

/// Held while the microphone is open: dropping it gives the sound back. Mute and restore run on the take's own
/// thread (one take at a time), so a restore never overtakes the mute it undoes.
pub struct Guard(());

impl Drop for Guard {
    fn drop(&mut self) {
        restore();
    }
}

/// Mutes the other apps until the guard is dropped, when `on` (the user's choice).
pub fn hush(on: bool) -> Option<Guard> {
    if !on {
        return None;
    }
    mute_others();
    Some(Guard(()))
}

/// Module start: a silence left by a Coucou that quit mid-take is undone.
pub fn restore_left_over() {
    restore();
}

fn list_path() -> std::path::PathBuf {
    crate::core::settings::local_dir().join("voice").join("hushed.json")
}

fn save_list(ids: &[String]) {
    let path = list_path();
    if ids.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(text) = serde_json::to_string(ids) {
        let _ = std::fs::write(path, text);
    }
}

fn load_list() -> Vec<String> {
    std::fs::read_to_string(list_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The sessions on the default output: (instance id, process, volume). Windows' own sounds are left out.
fn sessions() -> Vec<(String, u32, ISimpleAudioVolume)> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(devices) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(device) = devices.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return out };
        let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(list) = manager.GetSessionEnumerator() else { return out };
        for i in 0..list.GetCount().unwrap_or(0) {
            let Ok(control) = list.GetSession(i) else { continue };
            let Ok(control) = control.cast::<IAudioSessionControl2>() else { continue };
            if control.IsSystemSoundsSession().0 == 0 {
                continue; // S_OK = the system sounds session
            }
            let Ok(raw) = control.GetSessionInstanceIdentifier() else { continue };
            let id = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0 as *const _));
            let pid = control.GetProcessId().unwrap_or(0);
            if let Ok(volume) = control.cast::<ISimpleAudioVolume>() {
                out.push((id, pid, volume));
            }
        }
    }
    out
}

/// Every process whose parent chain leads to Coucou (its WebView2 processes play its sounds).
fn ours() -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let mut parent = std::collections::HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![std::process::id()] };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            parent.insert(e.th32ProcessID, e.th32ParentProcessID);
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    descendants(std::process::id(), &parent)
}

/// Pure: `root` and every process under it.
fn descendants(root: u32, parent: &std::collections::HashMap<u32, u32>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let p = out[i];
        out.extend(parent.iter().filter(|(c, pp)| **pp == p && **c != p && !out.contains(c)).map(|(c, _)| *c).collect::<Vec<_>>());
        i += 1;
    }
    out
}

fn mute_others() {
    let mut muted = load_list();
    let mine = ours();
    for (id, pid, volume) in sessions() {
        if pid == 0 || mine.contains(&pid) || muted.contains(&id) {
            continue;
        }
        unsafe {
            // Already muted by the user: theirs to unmute, not ours.
            if volume.GetMute().map(|m| m.as_bool()).unwrap_or(true) {
                continue;
            }
            if volume.SetMute(true, std::ptr::null()).is_ok() {
                muted.push(id);
            }
        }
    }
    save_list(&muted);
}

fn restore() {
    let muted = load_list();
    if muted.is_empty() {
        return;
    }
    for (id, _, volume) in sessions() {
        if muted.contains(&id) {
            unsafe {
                let _ = volume.SetMute(false, std::ptr::null());
            }
        }
    }
    save_list(&[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_processes_are_the_tree_under_us() {
        let parent = std::collections::HashMap::from([(10, 1), (11, 10), (12, 11), (20, 1), (21, 20), (10_000, 10_000)]);
        let mut d = descendants(10, &parent);
        d.sort();
        assert_eq!(d, [10, 11, 12]);
        assert_eq!(descendants(10_000, &parent), [10_000], "a process that is its own parent does not loop");
    }
}
