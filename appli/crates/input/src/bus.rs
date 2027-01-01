//! Le driver ViGEmBus, sans passer par une bibliothèque : cinq demandes, c'est tout.
//! La crate vigem-client attend jusqu'à une seconde sans pouvoir être interrompue, essaie 65 000 numéros quand le
//! driver refuse, et ne dit pas si Windows a vraiment créé (ou retiré) la manette. Ici on demande où elle en est.
use std::ffi::c_void;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_DEV_NOT_EXIST, ERROR_INVALID_DEVICE_OBJECT_PARAMETER, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::{GUID, PCWSTR};

const GUID_BUS: GUID = GUID::from_u128(0x96e42b22_f5e9_42f8_b043_ed0f932f014f);
const BRANCHE: u32 = 0x2AA004;
const DEBRANCHE: u32 = 0x2AA008;
const VERSION: u32 = 0x2AA00C;
const VIBRATIONS: u32 = 0x2AE804;
const RAPPORT: u32 = 0x2AA808;
const PLACE: u32 = 0x2AE81C;
const RAPPORT_PS4: u32 = 0x2AA80C;
const VIBRATIONS_PS4: u32 = 0x2AE810;

/// Ce que lit le jeu : la même chose que XINPUT_GAMEPAD.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rapport {
    pub boutons: u16,
    pub lt: u8,
    pub rt: u8,
    pub axes: [i16; 4], // gauche x y, droite x y ; haut = +
}

/// La même chose, comme la dit une manette PS4.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RapportPs4 {
    axes: [u8; 4], // 0 à 255, 128 au repos ; bas = +
    boutons: u16,
    special: u8,
    lt: u8,
    rt: u8,
}
impl From<Rapport> for RapportPs4 {
    fn from(r: Rapport) -> Self {
        let b = |bit: u16| r.boutons & bit != 0;
        // la croix est une boussole : 0 = haut, puis dans le sens des aiguilles d'une montre, 8 = rien
        let (x, y) = (b(8) as i8 - b(4) as i8, b(2) as i8 - b(1) as i8);
        let mut boutons = match (x, y) {
            (0, -1) => 0, (1, -1) => 1, (1, 0) => 2, (1, 1) => 3, (0, 1) => 4, (-1, 1) => 5, (-1, 0) => 6, (-1, -1) => 7,
            _ => 8,
        };
        // A croix, B rond, X carré, Y triangle, L1, R1, Share, Options, L3, R3
        for (xbox, ps4) in [(0x1000, 0x20), (0x2000, 0x40), (0x4000, 0x10), (0x8000, 0x80), (0x100, 0x100), (0x200, 0x200),
            (0x20, 0x1000), (0x10, 0x2000), (0x40, 0x4000), (0x80, 0x8000)] {
            if b(xbox) {
                boutons |= ps4;
            }
        }
        boutons |= ((r.lt > 0) as u16 * 0x400) | ((r.rt > 0) as u16 * 0x800);
        let a = |v: i16| ((v as i32 + 32768) >> 8) as u8;
        let bas = |v: i16| a((-(v as i32)).clamp(-32768, 32767) as i16);
        RapportPs4 { axes: [a(r.axes[0]), bas(r.axes[1]), a(r.axes[2]), bas(r.axes[3])], boutons, special: b(0x400) as u8, lt: r.lt, rt: r.rt }
    }
}

/// Un évènement Windows, pour réveiller un thread.
pub struct Signal(pub HANDLE);
unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}
impl Signal {
    pub fn new(manuel: bool) -> Self {
        // en cas d'échec (plus de mémoire), le handle est nul : les attentes échouent tout de suite, voir `attend`
        Signal(unsafe { CreateEventW(None, manuel, false, PCWSTR::null()) }.unwrap_or_default())
    }
    pub fn sonne(&self) {
        let _ = unsafe { SetEvent(self.0) };
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panne {
    Absent,
    Bloque(u32),
    TropVieux,
}

/// Où en est une manette branchée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suivi {
    Absente,    // Windows ne l'a pas encore créée, ou plus
    PasPrete,   // créée, mais sans place XInput
    Prete(u32), // place 0 à 3
}

/// Une connexion au driver. La fermer débranche ses manettes, à condition que Windows ait fini de les créer.
pub struct Bus {
    h: HANDLE,
    fait: Signal,
}
unsafe impl Send for Bus {}

impl Bus {
    pub fn ouvre() -> Result<Bus, Panne> {
        let mut panne = Panne::Absent;
        for chemin in chemins() {
            let h = unsafe {
                CreateFileW(PCWSTR(chemin.as_ptr()), GENERIC_READ.0 | GENERIC_WRITE.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None,
                    OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None)
            };
            match h {
                Ok(h) => {
                    let bus = Bus { h, fait: Signal::new(true) };
                    if bus.demande(VERSION, &mut [8, 1], false).is_ok() {
                        return Ok(bus);
                    }
                    panne = Panne::TropVieux;
                }
                Err(e) => panne = Panne::Bloque(e.code().0 as u32 & 0xFFFF),
            }
        }
        Err(panne)
    }

    /// Une demande au driver, qui répond tout de suite. `v` commence toujours par sa taille.
    fn demande<T>(&self, code: u32, v: &mut T, reponse: bool) -> Result<(), WIN32_ERROR> {
        let (p, n) = (v as *mut T as *mut c_void, size_of::<T>() as u32);
        let mut o = OVERLAPPED { hEvent: self.fait.0, ..Default::default() };
        let mut lus = 0;
        unsafe {
            if DeviceIoControl(self.h, code, Some(p), n, reponse.then_some(p), if reponse { n } else { 0 }, None, Some(&mut o)).is_ok() {
                return Ok(());
            }
            match GetLastError() {
                ERROR_IO_PENDING => GetOverlappedResult(self.h, &o, &mut lus, true).map_err(|_| GetLastError()),
                e => Err(e),
            }
        }
    }

    /// Branche une manette filaire, Xbox 360 ou PS4. Un numéro déjà pris (par un autre programme aussi) est refusé.
    /// On garde les plus petits : Windows réinstalle tout, donc traîne, à chaque numéro qu'il n'a jamais vu.
    pub fn branche(&self, ps4: bool) -> Result<u32, WIN32_ERROR> {
        let mut erreur = ERROR_DEV_NOT_EXIST;
        let (genre, modele) = if ps4 { (2, 0x05C4_054C) } else { (0, 0x028E_045E) };
        for no in 1..=32u32 {
            match self.demande(BRANCHE, &mut [16, no, genre, modele], false) {
                Ok(()) => return Ok(no),
                Err(e) => erreur = e,
            }
        }
        Err(erreur)
    }

    pub fn debranche(&self, no: u32) {
        let _ = self.demande(DEBRANCHE, &mut [8, no], false);
    }

    pub fn suivi(&self, no: u32) -> Result<Suivi, WIN32_ERROR> {
        let mut v = [12, no, 0];
        match self.demande(PLACE, &mut v, true) {
            Ok(()) => Ok(Suivi::Prete(v[2])),
            Err(ERROR_DEV_NOT_EXIST) => Ok(Suivi::Absente),
            Err(ERROR_INVALID_DEVICE_OBJECT_PARAMETER) => Ok(Suivi::PasPrete),
            Err(e) => Err(e),
        }
    }

    pub fn rapport(&self, no: u32, ps4: bool, r: Rapport) -> Result<(), WIN32_ERROR> {
        if ps4 {
            #[repr(C)]
            struct V(u32, u32, RapportPs4);
            return self.demande(RAPPORT_PS4, &mut V(size_of::<V>() as u32, no, r.into()), false);
        }
        #[repr(C)]
        struct V(u32, u32, Rapport);
        self.demande(RAPPORT, &mut V(size_of::<V>() as u32, no, r), false)
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.h) };
    }
}

/// Les adresses des bus ViGEm présents, chacune finie par un zéro.
fn chemins() -> Vec<Vec<u16>> {
    let mut n = 0;
    let mut liste = Vec::new();
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut n, &GUID_BUS, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT) == CR_SUCCESS && n > 1 {
            liste.resize(n as usize, 0u16);
            if CM_Get_Device_Interface_ListW(&GUID_BUS, PCWSTR::null(), &mut liste, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
                liste.clear();
            }
        }
    }
    liste.split(|&c| c == 0).filter(|c| !c.is_empty()).map(|c| [c, &[0]].concat()).collect()
}

/// La demande "préviens-moi quand le jeu fait vibrer la manette", qui reste en attente chez le driver.
/// Elle ne doit ni bouger ni disparaître tant que le driver peut écrire dedans : d'où la boîte et le Drop.
pub struct Vibrations<'a> {
    bus: &'a Bus,
    no: u32,
    ps4: bool,
    pub signal: Signal,
    v: Box<Notif>,
    en_cours: bool,
}
#[repr(C)]
struct Notif {
    o: OVERLAPPED,
    taille: u32,
    no: u32,
    moteurs: [u8; 2], // Xbox : gros, petit ; PS4 : petit, gros
    led: [u8; 6],
}
/// XUSB_REQUEST_NOTIFICATION et DS4_REQUEST_NOTIFICATION, bourrage compris
const fn taille_notif(ps4: bool) -> u32 {
    if ps4 { 16 } else { 12 }
}

impl<'a> Vibrations<'a> {
    pub fn new(bus: &'a Bus, no: u32, ps4: bool) -> Self {
        let signal = Signal::new(true);
        let o = OVERLAPPED { hEvent: signal.0, ..Default::default() };
        let mut s = Vibrations { bus, no, ps4, signal, v: Box::new(Notif { o, taille: 0, no: 0, moteurs: [0; 2], led: [0; 6] }), en_cours: false };
        s.demande();
        s
    }
    fn demande(&mut self) {
        let v: *mut Notif = &mut *self.v;
        unsafe {
            let (n, code) = (taille_notif(self.ps4), if self.ps4 { VIBRATIONS_PS4 } else { VIBRATIONS });
            (*v).taille = n;
            (*v).no = self.no;
            let p = &raw mut (*v).taille as *mut c_void;
            self.en_cours = DeviceIoControl(self.bus.h, code, Some(p), n, Some(p), n, None, Some(&raw mut (*v).o))
                .is_ok() || GetLastError() == ERROR_IO_PENDING;
        }
    }
    /// À appeler quand `signal` sonne : la force des deux moteurs (gros, petit). None = le driver ne répond plus.
    pub fn lis(&mut self) -> Option<(u8, u8)> {
        let mut lus = 0;
        if !self.en_cours {
            return None;
        }
        self.en_cours = false;
        unsafe { GetOverlappedResult(self.bus.h, &self.v.o, &mut lus, true) }.ok()?;
        let [a, b] = self.v.moteurs;
        let r = if self.ps4 { (b, a) } else { (a, b) };
        self.demande();
        Some(r)
    }
    pub fn active(&self) -> bool {
        self.en_cours
    }
    pub fn prete(&self) -> bool {
        const EN_ATTENTE: usize = 0x103; // STATUS_PENDING, le driver le remplace quand il a fini
        self.en_cours && unsafe { (&raw const self.v.o.Internal).read_volatile() } != EN_ATTENTE
    }
}
impl Drop for Vibrations<'_> {
    fn drop(&mut self) {
        if self.en_cours {
            let mut lus = 0;
            unsafe {
                let _ = CancelIoEx(self.bus.h, Some(&self.v.o));
                let _ = GetOverlappedResult(self.bus.h, &self.v.o, &mut lus, true);
            }
        }
    }
}
