//! La carte graphique (un seul périphérique D3D11 pour tout le monde), les écrans, l'horloge et les priorités.
use anyhow::{Context, Result, anyhow};
use std::sync::OnceLock;
use windows::Wdk::Graphics::Direct3D::{D3DKMT_SCHEDULINGPRIORITYCLASS_ABOVE_NORMAL, D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH, D3DKMTSetProcessSchedulingPriorityClass};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::core::{Interface, PCWSTR, w};

use crate::Ecran;

/// Horloge de l'hôte en microsecondes (QueryPerformanceCounter, la même que celle de l'écran et du son).
pub fn maintenant() -> u64 {
    let mut t = 0;
    unsafe { _ = QueryPerformanceCounter(&mut t) };
    qpc_us(t)
}

pub fn qpc_us(t: i64) -> u64 {
    static F: OnceLock<i64> = OnceLock::new();
    let f = *F.get_or_init(|| {
        let mut f = 0;
        unsafe { _ = QueryPerformanceFrequency(&mut f) };
        f.max(1)
    });
    (t.max(0) as u128 * 1_000_000 / f as u128) as u64
}

/// Dort jusqu'à une heure précise (à une demi-milliseconde près, sans toucher à l'horloge de tout Windows).
pub struct Minuterie(HANDLE);
unsafe impl Send for Minuterie {}

impl Minuterie {
    pub fn new() -> Result<Self> {
        unsafe {
            let h = CreateWaitableTimerExW(None, PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
                .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0))?;
            Ok(Self(h))
        }
    }

    pub fn jusqua(&self, us: u64) {
        let reste = us.saturating_sub(maintenant());
        if reste < 50 {
            return;
        }
        unsafe {
            if SetWaitableTimer(self.0, &(-(reste as i64) * 10), 0, None, None, false).is_ok() {
                WaitForSingleObject(self.0, (reste / 1000) as u32 + 20);
            } else {
                std::thread::sleep(std::time::Duration::from_micros(reste));
            }
        }
    }
}

impl Drop for Minuterie {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// Le jeu prend tout : on passe devant pour les quelques fractions de milliseconde dont on a besoin.
/// À faire une fois pour le programme. Rien ici ne demande les droits admin, et rien n'est grave si ça rate.
pub fn priorite_programme() {
    static FAIT: OnceLock<()> = OnceLock::new();
    FAIT.get_or_init(|| unsafe {
        let moi = GetCurrentProcess();
        if D3DKMTSetProcessSchedulingPriorityClass(moi, D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH).is_err() {
            _ = D3DKMTSetProcessSchedulingPriorityClass(moi, D3DKMT_SCHEDULINGPRIORITYCLASS_ABOVE_NORMAL);
        }
        // Windows 11 endort les programmes dont la fenêtre est cachée (par le jeu, justement) : non merci.
        // (Windows 10 ne connaît que le premier réglage, et refuse les deux ensemble)
        let deux = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        for m in [PROCESS_POWER_THROTTLING_EXECUTION_SPEED, deux] {
            let p = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: m, StateMask: 0 };
            _ = SetProcessInformation(moi, ProcessPowerThrottling, &p as *const _ as _, size_of_val(&p) as u32);
        }
    });
}

/// Même chose pour le thread en cours, tant que la valeur rendue est gardée.
pub struct Priorite(HANDLE);

pub fn priorite_thread() -> Priorite {
    unsafe {
        let mut i = 0;
        match AvSetMmThreadCharacteristicsW(w!("Capture"), &mut i) {
            Ok(h) => {
                _ = AvSetMmThreadPriority(h, AVRT_PRIORITY_CRITICAL);
                Priorite(h)
            }
            Err(_) => {
                _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
                Priorite(HANDLE::default())
            }
        }
    }
}

impl Drop for Priorite {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { _ = AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

/// Pour lire les vraies tailles en pixels, quel que soit le zoom de Windows et le réglage du programme.
pub struct VraisPixels(DPI_AWARENESS_CONTEXT);

impl VraisPixels {
    pub fn new() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for VraisPixels {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn texte(t: &[u16]) -> String {
    String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())])
}

/// Ce que Windows sait des écrans branchés : (nom GDI, identifiant stable, nom commercial, blanc du bureau en nits si HDR).
fn details() -> Vec<(String, String, String, f32)> {
    unsafe {
        let (mut nc, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut nc, &mut nm).is_err() {
            return vec![];
        }
        let mut chemins = vec![DISPLAYCONFIG_PATH_INFO::default(); nc as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut nc, chemins.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return vec![];
        }
        chemins.truncate(nc as usize);
        chemins
            .iter()
            .map(|c| {
                let tete = |genre, taille: usize, id| DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: genre, size: taille as u32, adapterId: c.targetInfo.adapterId, id };
                let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                s.header = tete(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size_of_val(&s), c.sourceInfo.id);
                s.header.adapterId = c.sourceInfo.adapterId;
                DisplayConfigGetDeviceInfo(&mut s.header);
                let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                t.header = tete(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size_of_val(&t), c.targetInfo.id);
                DisplayConfigGetDeviceInfo(&mut t.header);
                let mut b = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
                b.header = tete(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, size_of_val(&b), c.targetInfo.id);
                let blanc = if DisplayConfigGetDeviceInfo(&mut b.header) == 0 { b.SDRWhiteLevel as f32 * 80.0 / 1000.0 } else { 0.0 };
                (texte(&s.viewGdiDeviceName), texte(&t.monitorDevicePath), texte(&t.monitorFriendlyDeviceName), if blanc >= 80.0 { blanc } else { 200.0 })
            })
            .collect()
    }
}

/// Un écran tel que DXGI le voit, avec la carte qui le possède.
pub struct Sortie {
    pub ecran: Ecran,
    pub carte: IDXGIAdapter1,
    pub sortie: IDXGIOutput,
    pub tour: u32, // quarts de tour
    pub blanc: f32,
}

pub fn sorties() -> Result<Vec<Sortie>> {
    let _px = VraisPixels::new();
    let infos = details();
    let mut liste: Vec<Sortie> = vec![];
    unsafe {
        let usine: IDXGIFactory1 = CreateDXGIFactory1()?;
        for i in 0.. {
            let Ok(carte) = usine.EnumAdapters1(i) else { break };
            for j in 0.. {
                let Ok(sortie) = carte.EnumOutputs(j) else { break };
                let Ok(d) = sortie.GetDesc() else { continue };
                if !d.AttachedToDesktop.as_bool() {
                    continue;
                }
                let gdi = texte(&d.DeviceName);
                let info = infos.iter().find(|x| x.0 == gdi);
                let r = d.DesktopCoordinates;
                liste.push(Sortie {
                    ecran: Ecran {
                        id: info.map(|x| x.1.clone()).filter(|x| !x.is_empty()).unwrap_or_else(|| gdi.clone()),
                        nom: info.map(|x| x.2.clone()).unwrap_or_default(),
                        x: r.left,
                        y: r.top,
                        w: r.right - r.left,
                        h: r.bottom - r.top,
                        principal: r.left == 0 && r.top == 0,
                    },
                    carte: carte.clone(),
                    sortie,
                    tour: (d.Rotation.0 as u32).saturating_sub(1) % 4,
                    blanc: info.map_or(200.0, |x| x.3),
                });
            }
        }
    }
    liste.sort_by_key(|s| (!s.ecran.principal, s.ecran.x, s.ecran.y));
    for (i, s) in liste.iter_mut().enumerate() {
        s.ecran.nom = if s.ecran.nom.is_empty() { format!("Écran {}", i + 1) } else { format!("Écran {} ({})", i + 1, s.ecran.nom) };
    }
    Ok(liste)
}

/// Le périphérique D3D11 partagé par la capture, la conversion et les encodeurs.
#[derive(Clone)]
pub struct Carte {
    pub dev: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub verrou: ID3D11Multithread,
    pub luid: LUID,
    pub nvidia: bool,
}

impl Carte {
    /// `None` : la première vraie carte graphique.
    pub fn new(adaptateur: Option<&IDXGIAdapter1>) -> Result<Self> {
        unsafe {
            let a = match adaptateur {
                Some(a) => a.clone(),
                None => {
                    let usine: IDXGIFactory1 = CreateDXGIFactory1()?;
                    usine.EnumAdapters1(0).context("aucune carte graphique")?
                }
            };
            let d = a.GetDesc1()?;
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                &a,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .context("la carte graphique ne répond pas (D3D11)")?;
            let (dev, ctx) = (dev.ok_or_else(|| anyhow!("pas de D3D11"))?, ctx.ok_or_else(|| anyhow!("pas de D3D11"))?);
            let verrou: ID3D11Multithread = ctx.cast()?;
            _ = verrou.SetMultithreadProtected(true);
            let g: IDXGIDevice = dev.cast()?;
            _ = g.SetGPUThreadPriority(7).or_else(|_| g.SetGPUThreadPriority(1));
            Ok(Self { dev, ctx, verrou, luid: d.AdapterLuid, nvidia: d.VendorId == 0x10de })
        }
    }

    /// La carte a-t-elle planté (driver mis à jour, TDR) ? Si oui, tout est à recréer.
    pub fn perdue(&self) -> bool {
        unsafe { self.dev.GetDeviceRemovedReason().is_err() }
    }
}
