//! Faire de la place avant de rejoindre : les applis ouvertes de l'utilisateur, et leur fermeture quand il l'a demandee dans la fenetre.
//! Avec ses droits a lui, rien de plus : ce que Windows ou le lycee protege reste ouvert, et on le dit.
//! Jamais sur ordre de l'hote : seule l'interface locale peut le demander.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, PWSTR, w};

/// Sans fenetre, on ne propose que ce qui est connu, ou gros.
const CONNUES: &[&str] = &[
    "discord", "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "steam", "epicgameslauncher", "spotify", "teams", "ms-teams", "onedrive", "whatsapp",
    "telegram", "slack", "zoom", "skype", "battle.net", "eadesktop", "riotclientservices", "ubisoftconnect", "upc", "galaxyclient", "googledrivefs", "dropbox", "wallpaper32", "wallpaper64",
];
const GROS: u64 = 30 << 20;
/// Ce qu'on laisse toujours : manettes et peripheriques, VPN (la connexion tomberait), accessibilite, securite, et les agents du lycee.
const LAISSE: &[&str] = &[
    "ds4windows", "gameinput", "xbox", "joytokey", "rewasd", "lghub", "logi", "razer", "icue", "steelseries", "synaptics", "elan", "nvidia", "nvcontainer", "radeon", "amdrsserv", "igfx",
    "intel", "realtek", "rtk", "vpn", "wireguard", "tailscale", "zerotier", "warp", "nvda", "jaws", "defender", "msmpeng", "kaspersky", "bitdefender", "avast", "avg",
    "norton", "mcafee", "eset", "malwarebytes", "unowhy", "hisqool",
    // des morceaux de Windows, qui se relancent tout seuls
    "tabtip", "microsoftwindows.", "microsoft.yourphone", "microsoft.startexperiencesapp", "microsoft.edge.gameassist", "microsoft.widgets",
];

pub struct App {
    pub cle: String, // le chemin du programme
    pub nom: String,
    pub mo: u64,
    pids: Vec<u32>,
}

struct Poignee(HANDLE);
impl Drop for Poignee {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
fn ouvre(pid: u32, droits: PROCESS_ACCESS_RIGHTS) -> Option<Poignee> {
    unsafe { OpenProcess(droits, false, pid) }.ok().map(Poignee)
}

fn chemin(p: &Poignee) -> Option<String> {
    let mut t = [0u16; 1024];
    let mut n = t.len() as u32;
    unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(t.as_mut_ptr()), &mut n) }.ok()?;
    Some(String::from_utf16_lossy(&t[..n as usize]))
}

/// (pid, parent) de tout ce qui tourne.
fn programmes() -> Vec<(u32, u32)> {
    let mut l = vec![];
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Poignee) else { return l };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(s.0, &mut e).is_ok();
        while ok {
            l.push((e.th32ProcessID, e.th32ParentProcessID));
            ok = Process32NextW(s.0, &mut e).is_ok();
        }
    }
    l
}

unsafe extern "system" fn note(h: HWND, l: LPARAM) -> BOOL {
    unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
    true.into()
}
fn pid_de(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
/// Les vraies fenetres (celles de la barre des taches), et a qui elles sont.
fn fenetres() -> Vec<(HWND, u32)> {
    let mut l: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(note), LPARAM(&mut l as *mut _ as isize)) };
    let mut r = vec![];
    for h in l {
        unsafe {
            let mut cachee = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cachee as *mut _ as *mut c_void, 4);
            if !IsWindowVisible(h).as_bool() || cachee != 0 || GetWindowTextLengthW(h) == 0 || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                continue;
            }
            let p = pid_de(h);
            r.push((h, p));
            // une appli du Store est rangee dans le cadre d'un programme de Windows
            let mut dedans: Vec<HWND> = vec![];
            let _ = EnumChildWindows(Some(h), Some(note), LPARAM(&mut dedans as *mut _ as isize));
            r.extend(dedans.into_iter().map(pid_de).filter(|&q| q != p).collect::<HashSet<_>>().into_iter().map(|q| (h, q)));
        }
    }
    r
}

/// Le nom que le programme se donne (« Google Chrome »), sinon celui du fichier.
fn nom(chemin: &str) -> String {
    let lit = || unsafe {
        let c = HSTRING::from(chemin);
        let n = GetFileVersionInfoSizeW(&c, None);
        let mut d = vec![0u8; n as usize];
        if n == 0 || GetFileVersionInfoW(&c, None, n, d.as_mut_ptr() as *mut c_void).is_err() {
            return None;
        }
        let (mut p, mut l) = (std::ptr::null_mut::<c_void>(), 0u32);
        if !VerQueryValueW(d.as_ptr() as *const c_void, w!("\\VarFileInfo\\Translation"), &mut p, &mut l).as_bool() || l < 4 {
            return None;
        }
        let [a, b] = *(p as *const [u16; 2]);
        let q = HSTRING::from(format!("\\StringFileInfo\\{a:04x}{b:04x}\\FileDescription"));
        if !VerQueryValueW(d.as_ptr() as *const c_void, &q, &mut p, &mut l).as_bool() || l < 2 {
            return None;
        }
        let t = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, l as usize));
        Some(t.trim_matches(|c: char| c == '\0' || c.is_whitespace()).chars().take(40).collect::<String>()).filter(|t| !t.is_empty())
    };
    lit().unwrap_or_else(|| fichier(chemin).to_string())
}
fn fichier(chemin: &str) -> &str {
    let f = chemin.rsplit('\\').next().unwrap_or(chemin);
    f.len().checked_sub(4).filter(|&i| f.is_char_boundary(i) && f[i..].eq_ignore_ascii_case(".exe")).map_or(f, |i| &f[..i])
}

/// A laisser tranquille, d'apres son chemin (en minuscules).
fn intouchable(c: &str, windows: &str) -> bool {
    c.starts_with(windows) || LAISSE.iter().any(|n| c.split('\\').skip(1).any(|m| m.starts_with(n)) || ((n.len() > 4 || *n == "vpn") && fichier(c).contains(n)))
}

/// Ce qu'on peut proposer de fermer, le plus gros d'abord. `essai` (tests) : seulement les programmes « canape-test… ».
pub fn liste(essai: bool) -> Vec<App> {
    let tous = programmes();
    let parents: HashMap<u32, u32> = tous.iter().copied().collect();
    let moi = std::process::id();
    let session = |pid| {
        let mut s = u32::MAX;
        unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
    };
    let ici = session(moi);
    // nous, ceux qui nous ont lances, et la page de Canape (WebView2)
    let remonte = |mut p: u32| {
        let mut l = vec![p];
        while let Some(&q) = parents.get(&p).filter(|&&q| q != 0 && l.len() < 32) {
            l.push(q);
            p = q;
        }
        l
    };
    let nous: HashSet<u32> = remonte(moi).into_iter().chain(tous.iter().map(|t| t.0).filter(|&p| remonte(p).contains(&moi))).collect();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase() + "\\";
    let visibles: HashSet<u32> = fenetres().into_iter().map(|f| f.1).collect();

    let mut groupes: BTreeMap<String, (String, u64, Vec<u32>, bool)> = BTreeMap::new();
    let mut gardes: HashSet<String> = std::env::current_exe().iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
    for &(pid, _) in &tous {
        if pid == 0 || session(pid) != ici {
            continue;
        }
        let Some(p) = ouvre(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { continue };
        let Some(c) = chemin(&p) else { continue };
        let cle = c.to_lowercase();
        if nous.contains(&pid) {
            gardes.insert(cle);
            continue;
        }
        let mut m = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
        let _ = unsafe { K32GetProcessMemoryInfo(p.0, &mut m, m.cb) };
        let g = groupes.entry(cle).or_insert_with(|| (c, 0, vec![], false));
        g.1 += m.WorkingSetSize as u64;
        g.2.push(pid);
        g.3 |= visibles.contains(&pid);
    }
    let mut l: Vec<App> = groupes
        .into_iter()
        .filter(|(cle, g)| {
            let f = fichier(cle);
            if essai && !f.starts_with("canape-test") {
                return false;
            }
            !gardes.contains(cle) && f != "canape" && f != "msedgewebview2" && !intouchable(cle, &windows) && (g.3 || g.1 >= GROS || CONNUES.contains(&f))
        })
        .map(|(cle, g)| App { cle, nom: nom(&g.0), mo: g.1 >> 20, pids: g.2 })
        .collect();
    l.sort_by_key(|a| std::cmp::Reverse(a.mo));
    l
}

/// Ferme ces applis : on demande poliment (Chrome retient ses onglets), puis on termine ce qui reste. Renvoie les noms de celles qui ont resiste.
pub fn ferme(cles: &HashSet<String>, essai: bool) -> Vec<String> {
    let choix = || liste(essai).into_iter().filter(|a| cles.contains(&a.cle)).collect::<Vec<_>>();
    let vise: HashSet<u32> = choix().iter().flat_map(|a| a.pids.clone()).collect();
    for (h, _) in fenetres().into_iter().filter(|f| vise.contains(&f.1)) {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
    let debut = Instant::now();
    while debut.elapsed() < Duration::from_secs(3) && !choix().is_empty() {
        std::thread::sleep(Duration::from_millis(200));
    }
    // certaines se relancent toutes seules : trois passages
    for _ in 0..3 {
        let reste = choix();
        if reste.is_empty() {
            return vec![];
        }
        for p in reste.iter().flat_map(|a| &a.pids).filter_map(|&p| ouvre(p, PROCESS_TERMINATE)) {
            let _ = unsafe { TerminateProcess(p.0, 1) };
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    choix().into_iter().map(|a| a.nom).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ce_qu_on_laisse() {
        let w = r"c:\windows\";
        for c in [r"c:\windows\explorer.exe", r"c:\program files\hisqool\agent.exe", r"c:\program files\unowhy\x.exe", r"c:\program files\nordvpn\nordvpn.exe",
                  r"c:\users\a\ds4windows\ds4windows.exe", r"c:\program files\nvidia corporation\app\nvidia app.exe"] {
            assert!(intouchable(c, w), "{c}");
        }
        for c in [r"c:\program files\google\chrome\application\chrome.exe", r"c:\users\a\appdata\local\discord\app-1\discord.exe", r"c:\users\vpn\jeu.exe2\word.exe"] {
            assert_eq!(intouchable(c, w), c.contains(r"\vpn\"), "{c}");
        }
        assert_eq!(fichier(r"c:\a\Discord.EXE"), "Discord");
    }

    /// Regarde seulement, sur ce PC : cargo test -p canape regarde -- --ignored --nocapture
    #[test]
    #[ignore]
    fn regarde() {
        let t = Instant::now();
        for a in liste(false) {
            println!("{:>5} Mo  {}  ({} programmes)  {}", a.mo, a.nom, a.pids.len(), a.cle);
        }
        println!("{:?}", t.elapsed());
    }
}
