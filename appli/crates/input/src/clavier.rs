//! Clavier et souris vers Windows (SendInput).
//!
//! SendInput attend tous les programmes qui surveillent le clavier ou la souris, jusqu'à une seconde chacun s'ils sont
//! plantés. Tout passe donc par une file et un seul thread, pour ne jamais figer celui qui reçoit les invités.
use crate::Zone;
use std::collections::VecDeque;
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Pause est la seule touche que SendInput ne sait pas envoyer par son scancode (E1 1D 45).
pub const PAUSE: u16 = 0xE11D;

/// Code physique de la touche (navigateur) -> scancode Windows. 0xE000 = touche étendue.
/// On passe par la position physique, donc l'AZERTY marche tout seul.
pub fn scancode(code: &str) -> Option<u16> {
    // les rangées de lettres et de chiffres se suivent
    const RANGEES: [(&str, u16, &str); 4] =
        [("Digit", 0x02, "1234567890"), ("Key", 0x10, "QWERTYUIOP"), ("Key", 0x1E, "ASDFGHJKL"), ("Key", 0x2C, "ZXCVBNM")];
    for (debut, scan, touches) in RANGEES {
        if let Some(t) = code.strip_prefix(debut) && t.len() == 1 && let Some(i) = touches.find(t) {
            return Some(scan + i as u16);
        }
    }
    Some(match code {
        "Escape" => 0x01, "Minus" => 0x0C, "Equal" => 0x0D, "Backspace" => 0x0E, "Tab" => 0x0F,
        "BracketLeft" => 0x1A, "BracketRight" => 0x1B, "Enter" => 0x1C, "ControlLeft" => 0x1D,
        "Semicolon" => 0x27, "Quote" => 0x28, "Backquote" => 0x29, "ShiftLeft" => 0x2A,
        "Backslash" => 0x2B, "Comma" => 0x33, "Period" => 0x34, "Slash" => 0x35, "ShiftRight" => 0x36,
        "NumpadMultiply" => 0x37, "AltLeft" => 0x38, "Space" => 0x39, "CapsLock" => 0x3A,
        "F1" => 0x3B, "F2" => 0x3C, "F3" => 0x3D, "F4" => 0x3E, "F5" => 0x3F, "F6" => 0x40, "F7" => 0x41, "F8" => 0x42,
        "F9" => 0x43, "F10" => 0x44, "F11" => 0x57, "F12" => 0x58,
        "NumLock" => 0x45, // sans E0, contrairement à l'ancienne version : Windows ne connaît pas de touche E0 45
        "ScrollLock" => 0x46, "Numpad7" => 0x47, "Numpad8" => 0x48,
        "Numpad9" => 0x49, "NumpadSubtract" => 0x4A, "Numpad4" => 0x4B, "Numpad5" => 0x4C,
        "Numpad6" => 0x4D, "NumpadAdd" => 0x4E, "Numpad1" => 0x4F, "Numpad2" => 0x50,
        "Numpad3" => 0x51, "Numpad0" => 0x52, "NumpadDecimal" => 0x53, "IntlBackslash" => 0x56,
        "NumpadEnter" => 0xE01C, "ControlRight" => 0xE01D, "NumpadDivide" => 0xE035, "PrintScreen" => 0xE037,
        "AltRight" => 0xE038, "Home" => 0xE047, "ArrowUp" => 0xE048, "PageUp" => 0xE049, "ArrowLeft" => 0xE04B,
        "ArrowRight" => 0xE04D, "End" => 0xE04F, "ArrowDown" => 0xE050, "PageDown" => 0xE051, "Insert" => 0xE052,
        "Delete" => 0xE053, "MetaLeft" => 0xE05B, "MetaRight" => 0xE05C, "ContextMenu" => 0xE05D, "Pause" => PAUSE,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geste {
    Touche(u16, bool),
    Bouton(u8, bool), // numéros du navigateur : gauche, milieu, droite, puis les deux du côté
    Va(Option<Zone>, f64, f64),
    Bouge(i32, i32),
    Molette(i32),
}

#[derive(Default)]
struct File {
    gestes: VecDeque<Geste>,
    occupe: bool,
}
struct Guichet {
    file: Mutex<File>,
    travail: Condvar,
    vide: Condvar,
}
/// Au-delà, Windows ne suit plus : on laisse tomber les nouveaux appuis et mouvements, jamais les relâchements.
const PLEIN: usize = 512;

static GUICHET: LazyLock<Guichet> = LazyLock::new(|| {
    let _ = std::thread::Builder::new().name("clavier-souris".into()).spawn(tourne);
    Guichet { file: Default::default(), travail: Condvar::new(), vide: Condvar::new() }
});

fn verrou(g: &Guichet) -> MutexGuard<'_, File> {
    g.file.lock().unwrap_or_else(|e| e.into_inner())
}

/// Rend `false` si le geste a été laissé tomber.
pub fn fais(g: Geste) -> bool {
    let guichet = &*GUICHET;
    let mut f = verrou(guichet);
    let plein = f.gestes.len() >= PLEIN;
    // les mouvements qui attendent encore se regroupent
    match (f.gestes.back_mut(), g) {
        (Some(Geste::Va(z, x, y)), Geste::Va(z2, x2, y2)) => (*z, *x, *y) = (z2, x2, y2),
        (Some(Geste::Bouge(x, y)), Geste::Bouge(x2, y2)) => (*x, *y) = (x.saturating_add(x2), y.saturating_add(y2)),
        (Some(Geste::Molette(v)), Geste::Molette(v2)) => *v = v.saturating_add(v2),
        _ if plein && !matches!(g, Geste::Touche(_, false) | Geste::Bouton(_, false)) => return false,
        _ => f.gestes.push_back(g),
    }
    guichet.travail.notify_one();
    true
}

/// Attend que tout soit parti (l'appli va peut-être se fermer juste après).
pub fn attends_fini(max: Duration) {
    let g = &*GUICHET;
    let _ = g.vide.wait_timeout_while(verrou(g), max, |f| f.occupe || !f.gestes.is_empty());
}

fn tourne() {
    unsafe {
        // des pixels physiques, même si l'appli n'a rien déclaré
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let g = &*GUICHET;
    let mut lot = VecDeque::new();
    loop {
        {
            let mut f = verrou(g);
            f.occupe = false;
            g.vide.notify_all();
            f = g.travail.wait_while(f, |f| f.gestes.is_empty()).unwrap_or_else(|e| e.into_inner());
            std::mem::swap(&mut lot, &mut f.gestes);
            f.occupe = true;
        }
        let bureau = bureau();
        let entrees: Vec<INPUT> = lot.drain(..).map(|g| entree(g, bureau)).collect();
        unsafe { SendInput(&entrees, size_of::<INPUT>() as i32) };
    }
}

/// Tous les écrans réunis, et l'écran principal.
fn bureau() -> (Zone, Zone) {
    let m = |i| unsafe { GetSystemMetrics(i) };
    (
        Zone { x: m(SM_XVIRTUALSCREEN), y: m(SM_YVIRTUALSCREEN), w: m(SM_CXVIRTUALSCREEN), h: m(SM_CYVIRTUALSCREEN) },
        Zone { x: 0, y: 0, w: m(SM_CXSCREEN), h: m(SM_CYSCREEN) },
    )
}

/// Le pixel visé (de 0 à 1 dans la zone), pris en son milieu, sur l'échelle de 0 à 65535 que Windows étale sur le bureau.
fn vise(f: f64, debut: i32, taille: i32, bureau: i32, etendue: i32) -> i32 {
    let taille = taille.max(1) as f64;
    // le petit plus rattrape les arrondis : 1/3 de 3 pixels, c'est bien le pixel 1
    let pixel = (f.clamp(0., 1.) * taille + 1e-6).floor().min(taille - 1.) + debut as f64 - bureau as f64;
    ((pixel + 0.5) * 65536. / etendue.max(1) as f64).clamp(0., 65535.) as i32
}

fn entree(g: Geste, (bureau, principal): (Zone, Zone)) -> INPUT {
    let souris = |dx, dy, donnee, flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: donnee, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    match g {
        Geste::Touche(scan, bas) => {
            let (vk, scan, mut flags) = match scan {
                PAUSE => (VK_PAUSE, 0x45, KEYBD_EVENT_FLAGS(0)),
                s if s > 0xFF => (VIRTUAL_KEY(0), s & 0xFF, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY),
                s => (VIRTUAL_KEY(0), s, KEYEVENTF_SCANCODE),
            };
            if !bas {
                flags |= KEYEVENTF_KEYUP;
            }
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
        }
        Geste::Bouton(b, bas) => {
            let (appui, relache, donnee) = match b {
                0 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                1 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
                2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                b => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, b as u32 - 2), // XBUTTON1 = précédent, XBUTTON2 = suivant
            };
            souris(0, 0, donnee, if bas { appui } else { relache })
        }
        Geste::Va(zone, x, y) => {
            let z = zone.unwrap_or(principal);
            souris(vise(x, z.x, z.w, bureau.x, bureau.w), vise(y, z.y, z.h, bureau.y, bureau.h), 0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
        }
        Geste::Bouge(dx, dy) => souris(dx, dy, 0, MOUSEEVENTF_MOVE),
        Geste::Molette(v) => souris(0, 0, v as u32, MOUSEEVENTF_WHEEL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chaque pixel de la zone est visé juste, quel que soit l'arrangement des écrans.
    #[test]
    fn tous_les_pixels() {
        let z = |x, y, w, h| Zone { x, y, w, h };
        for (bureau, zone) in [
            (z(0, 0, 2560, 1440), z(0, 0, 2560, 1440)),
            (z(-1920, -300, 1920 + 3840, 2160 + 300), z(0, 0, 3840, 2160)),
            (z(-1920, -300, 1920 + 3840, 2160 + 300), z(-1920, -300, 1920, 1080)),
            (z(0, 0, 1366, 768), z(0, 0, 1366, 768)),
        ] {
            for (z0, t, b0, e) in [(zone.x, zone.w, bureau.x, bureau.w), (zone.y, zone.h, bureau.y, bureau.h)] {
                for p in 0..t {
                    let n = vise(p as f64 / t as f64, z0, t, b0, e) as i64;
                    assert_eq!((n * e as i64 / 65536) as i32 + b0, z0 + p); // le calcul de Windows
                }
                assert_eq!((vise(1., z0, t, b0, e) as i64 * e as i64 / 65536) as i32 + b0, z0 + t - 1);
            }
        }
    }
    #[test]
    fn boutons_et_pause() {
        let b = bureau();
        let souris = |g| unsafe { entree(g, b).Anonymous.mi };
        let touche = |g| unsafe { entree(g, b).Anonymous.ki };
        let (s, k) = (souris(Geste::Bouton(4, true)), touche(Geste::Touche(PAUSE, false)));
        assert_eq!((s.dwFlags, s.mouseData), (MOUSEEVENTF_XDOWN, 2));
        assert_eq!((k.wVk, k.wScan, k.dwFlags), (VK_PAUSE, 0x45, KEYEVENTF_KEYUP));
        let k = touche(Geste::Touche(0xE04B, true));
        assert_eq!((k.wVk.0, k.wScan, k.dwFlags), (0, 0x4B, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY));
        assert_eq!(souris(Geste::Molette(-120)).mouseData as i32, -120);
    }
}
