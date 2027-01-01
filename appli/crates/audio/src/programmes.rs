//! Qui fait du bruit sur ce PC, et qui est le programme vocal.
use crate::App;
use crate::capture::Com;
use std::collections::HashMap;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, Interface, PWSTR};

/// Les programmes vocaux connus. En cas de doute entre deux, le plus haut dans la liste gagne.
pub type Vocaux = &'static [(&'static str, &'static str)];
pub const VOCAUX: Vocaux = &[
    ("discord.exe", "Discord"),
    ("discordptb.exe", "Discord PTB"),
    ("discordcanary.exe", "Discord Canary"),
    ("discorddevelopment.exe", "Discord Development"),
    ("vesktop.exe", "Vesktop"),
    ("equibop.exe", "Equibop"),
    ("legcord.exe", "Legcord"),
    ("armcord.exe", "ArmCord"),
    ("webcord.exe", "WebCord"),
    ("dorion.exe", "Dorion"),
    ("teamspeak.exe", "TeamSpeak"),
    ("ts3client_win64.exe", "TeamSpeak"),
    ("ts3client_win32.exe", "TeamSpeak"),
    ("mumble.exe", "Mumble"),
    ("ventrilo.exe", "Ventrilo"),
    ("guilded.exe", "Guilded"),
    ("stoat.exe", "Stoat"),
    ("revolt.exe", "Revolt"),
    ("element.exe", "Element"),
    ("skype.exe", "Skype"),
    ("signal.exe", "Signal"),
    ("telegram.exe", "Telegram"),
    ("whatsapp.exe", "WhatsApp"),
    ("whatsapp.root.exe", "WhatsApp"),
    ("zoom.exe", "Zoom"),
    ("ms-teams.exe", "Teams"),
    ("teams.exe", "Teams"),
    ("slack.exe", "Slack"),
];

/// Un programme gardé à l'œil. Tant que c'est ouvert, Windows ne redonne pas son numéro à un autre.
pub struct Poignee(pub HANDLE);
unsafe impl Send for Poignee {}
impl Poignee {
    fn ouvre(pid: u32, droits: PROCESS_ACCESS_RIGHTS) -> windows::core::Result<Self> {
        Ok(Poignee(unsafe { OpenProcess(droits, false, pid) }?))
    }
    /// Pour être prévenu quand il se ferme.
    pub fn guette(pid: u32) -> windows::core::Result<Self> {
        Self::ouvre(pid, PROCESS_SYNCHRONIZE)
    }
}
impl Drop for Poignee {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Proc {
    parent: u32,
    exe: String, // en minuscules
}

/// Une photo des programmes en cours.
pub struct Procs(HashMap<u32, Proc>);
impl Procs {
    pub fn photo() -> Self {
        let mut l = HashMap::new();
        unsafe {
            if let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Poignee) {
                let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
                let mut ok = Process32FirstW(h.0, &mut e).is_ok();
                while ok {
                    let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(260);
                    let exe = String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase();
                    l.insert(e.th32ProcessID, Proc { parent: e.th32ParentProcessID, exe });
                    ok = Process32NextW(h.0, &mut e).is_ok();
                }
            }
        }
        Procs(l)
    }
    /// Le parent, si c'est bien lui : son numéro a pu être redonné à un programme plus jeune.
    fn parent(&self, pid: u32) -> Option<u32> {
        let p = self.0.get(&pid)?.parent;
        if p == 0 || p == pid || !self.0.contains_key(&p) {
            return None;
        }
        match (naissance(p), naissance(pid)) {
            (Some(a), Some(b)) if a > b => None,
            _ => Some(p),
        }
    }
    /// Remonte jusqu'au premier du même nom : Discord, Chrome et les autres se découpent en plusieurs programmes,
    /// et Windows filtre un programme avec tous ceux qu'il a lancés. Il faut donc viser le premier.
    fn racine(&self, mut pid: u32) -> u32 {
        for _ in 0..32 {
            match self.parent(pid) {
                Some(p) if self.0[&p].exe == self.0[&pid].exe => pid = p,
                _ => break,
            }
        }
        pid
    }
    /// `pid` est-il `ancetre`, ou lancé par lui ?
    fn descend(&self, mut pid: u32, ancetre: u32) -> bool {
        for _ in 0..32 {
            if pid == ancetre {
                return true;
            }
            let Some(p) = self.parent(pid) else { break };
            pid = p;
        }
        false
    }
}

fn naissance(pid: u32) -> Option<u64> {
    let h = Poignee::ouvre(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let (mut n, mut x, mut y, mut z) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(h.0, &mut n, &mut x, &mut y, &mut z) }.ok()?;
    Some((n.dwHighDateTime as u64) << 32 | n.dwLowDateTime as u64)
}

/// Les programmes qui ont une session audio sur une des sorties : (pid, en train de jouer).
pub fn sessions() -> windows::core::Result<Vec<(u32, bool)>> {
    let mut l = Vec::new();
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let sorties = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..sorties.GetCount()? {
            // une sortie qui disparaît pendant qu'on regarde ne doit pas cacher les autres
            let Ok(s) = sorties.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)).and_then(|m| m.GetSessionEnumerator())
            else { continue };
            for j in 0..s.GetCount().unwrap_or(0) {
                let Ok(c) = s.GetSession(j).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                let etat = c.GetState().unwrap_or(AudioSessionStateExpired);
                let pid = c.GetProcessId().unwrap_or(0);
                // les sons de Windows (S_OK) ne sont pas un programme
                if pid != 0 && etat != AudioSessionStateExpired && c.IsSystemSoundsSession().0 != 0 {
                    l.push((pid, etat == AudioSessionStateActive));
                }
            }
        }
    }
    Ok(l)
}

pub fn apps() -> Vec<App> {
    let _com = Com::new();
    let (procs, moi) = (Procs::photo(), std::process::id());
    let mut l: Vec<(bool, App)> = Vec::new();
    for (pid, actif) in sessions().unwrap_or_default() {
        if !procs.0.contains_key(&pid) || procs.descend(pid, moi) {
            continue;
        }
        let pid = procs.racine(pid);
        match l.iter_mut().find(|(_, a)| a.pid == pid) {
            Some((a, _)) => *a |= actif,
            None => l.push((actif, App { pid, nom: nom(pid).unwrap_or_else(|| propre(&procs.0[&pid].exe)) })),
        }
    }
    // ceux qui jouent en ce moment d'abord
    l.sort_by_key(|(actif, a)| (!actif, a.nom.to_lowercase()));
    l.into_iter().map(|(_, a)| a).collect()
}

pub fn existe(pid: u32) -> bool {
    pid != 0 && Procs::photo().0.contains_key(&pid)
}

fn propre(nom: &str) -> String {
    let n = nom.strip_suffix(".exe").unwrap_or(nom);
    n.strip_suffix("-Win64-Shipping").unwrap_or(n).trim().into() // les jeux Unreal
}

/// Le nom qu'un programme se donne ("Google Chrome"), sinon celui de son fichier.
pub fn nom(pid: u32) -> Option<String> {
    let h = Poignee::ouvre(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut v = [0u16; 1024];
    let mut n = v.len() as u32;
    unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(v.as_mut_ptr()), &mut n) }.ok()?;
    let chemin = String::from_utf16_lossy(&v[..n as usize]);
    let fichier = propre(chemin.rsplit('\\').next()?);
    let nom = description(&HSTRING::from(&chemin)).filter(|d| !d.is_empty() && d != "BootstrapPackagedGame").unwrap_or(fichier);
    Some(propre(&nom).chars().filter(|c| !c.is_control()).take(60).collect::<String>()).filter(|n| !n.is_empty())
}

fn description(chemin: &HSTRING) -> Option<String> {
    unsafe {
        let n = GetFileVersionInfoSizeW(chemin, None);
        if n == 0 {
            return None;
        }
        let mut bloc = vec![0u32; n as usize / 4 + 1];
        GetFileVersionInfoW(chemin, None, n, bloc.as_mut_ptr() as _).ok()?;
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        let langue = if VerQueryValueW(bloc.as_ptr() as _, &HSTRING::from("\\VarFileInfo\\Translation"), &mut p, &mut n).as_bool() && n >= 4 {
            let l = std::slice::from_raw_parts(p as *const u16, 2);
            format!("{:04x}{:04x}", l[0], l[1])
        } else {
            "040904b0".into()
        };
        let cle = HSTRING::from(format!("\\StringFileInfo\\{langue}\\FileDescription"));
        if !VerQueryValueW(bloc.as_ptr() as _, &cle, &mut p, &mut n).as_bool() || n == 0 {
            return None;
        }
        let t = std::slice::from_raw_parts(p as *const u16, n as usize);
        Some(String::from_utf16_lossy(t).trim_matches(|c: char| c == '\0' || c.is_whitespace()).into())
    }
}

/// Le vocal à exclure : (pid du premier de l'arbre, nom). `actuel` est celui qu'on exclut déjà.
pub fn vocal(vocaux: Vocaux, actuel: Option<u32>) -> Option<(u32, &'static str)> {
    let procs = Procs::photo();
    let mut l: Vec<(u32, usize, usize)> = Vec::new(); // le premier de l'arbre, son rang dans la liste, combien ils sont
    for (pid, p) in &procs.0 {
        if let Some(rang) = vocaux.iter().position(|(exe, _)| *exe == p.exe) {
            let r = procs.racine(*pid);
            match l.iter_mut().find(|v| v.0 == r) {
                Some(v) => v.2 += 1,
                None => l.push((r, rang, 1)),
            }
        }
    }
    if l.len() > 1 {
        // Windows ne sait en exclure qu'un : celui qui a le son ouvert (en appel), sans changer pour rien, puis l'ordre de la liste
        let actifs: Vec<u32> = sessions().unwrap_or_default().into_iter().filter(|s| s.1).map(|s| s.0).collect();
        l.sort_by_cached_key(|&(r, rang, n)| (!actifs.iter().any(|p| procs.descend(*p, r)), Some(r) != actuel, rang, usize::MAX - n));
    }
    l.first().map(|&(r, rang, _)| (r, vocaux[rang].1))
}
