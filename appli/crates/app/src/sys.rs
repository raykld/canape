//! Les petits services de Windows dont l'appli a besoin.
use windows::Win32::Foundation::{CloseHandle, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject, POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, PWSTR};

const CF_UNICODETEXT: u32 = 13;

struct Presse;
impl Presse {
    fn ouvre() -> Option<Self> {
        // un autre programme peut l'avoir ouvert un instant
        (0..5).find_map(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            unsafe { OpenClipboard(None) }.ok().map(|_| Presse)
        })
    }
}
impl Drop for Presse {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

/// Le texte du presse-papiers (16 Ko max : on y cherche juste une invitation).
pub fn presse_papiers() -> Option<String> {
    let _p = Presse::ouvre()?;
    unsafe {
        let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let n = GlobalSize(h) / 2;
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return None;
        }
        let t = std::slice::from_raw_parts(p, n.min(8192));
        let t = String::from_utf16_lossy(&t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())]);
        let _ = GlobalUnlock(h);
        Some(t)
    }
}

pub fn copie(texte: &str) -> bool {
    let Some(_p) = Presse::ouvre() else { return false };
    let t: Vec<u16> = texte.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, t.len() * 2) else { return false };
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            return false;
        }
        p.copy_from_nonoverlapping(t.as_ptr(), t.len());
        let _ = GlobalUnlock(h);
        // une fois accepte, le bloc appartient a Windows
        EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0))).is_ok()
    }
}

/// Attend qu'un programme se termine.
pub fn attends_fin(pid: u32, ms: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, ms);
            let _ = CloseHandle(h);
        }
    }
}

pub fn message(texte: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(texte), &HSTRING::from("Canapé"), MB_OK | MB_ICONERROR) };
}

/// Tant que ca existe, l'ecran et le PC ne se mettent pas en veille.
pub struct Eveil(Option<HANDLE>);
unsafe impl Send for Eveil {}
unsafe impl Sync for Eveil {}
impl Eveil {
    pub fn new() -> Self {
        let mut raison: Vec<u16> = "Une partie Canapé est en cours\0".encode_utf16().collect();
        let c = REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(raison.as_mut_ptr()) },
        };
        let h = unsafe { PowerCreateRequest(&c) }.ok();
        if let Some(h) = h {
            unsafe {
                let _ = PowerSetRequest(h, PowerRequestDisplayRequired);
                let _ = PowerSetRequest(h, PowerRequestSystemRequired);
            }
        }
        Eveil(h)
    }
}
impl Drop for Eveil {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            unsafe {
                let _ = PowerClearRequest(h, PowerRequestDisplayRequired);
                let _ = PowerClearRequest(h, PowerRequestSystemRequired);
                let _ = CloseHandle(h);
            }
        }
    }
}
