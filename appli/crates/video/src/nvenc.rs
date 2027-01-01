//! L'encodeur des cartes NVIDIA, attaqué directement (nvEncodeAPI64.dll, livrée avec le driver).
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use std::ffi::CStr;
use std::mem::zeroed;
use std::sync::OnceLock;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, s, w};

use crate::Codec;
use crate::carte::Carte;
use crate::encode::{Bits, Demande, Encodeur};
use crate::nvapi::{self as nv, Ptr};
use crate::peintre::Nv12;

/// Les réglages fins, choisis en mesurant (examples/mesure.rs) sur la mire en 1080p et 1440p.
#[derive(Clone, Copy, Debug)]
pub struct Finesse {
    pub preset: usize, // 1 (rapide) à 7 (beau)
    pub passes: u32,   // 0 une passe, 1 deux passes dont une au quart, 2 deux passes entières
    pub aq: u32,       // 0 sans, 1 à 15 : force de la répartition des bits dans l'image
    pub tranches: u32, // H264 : morceaux qu'un PC sans puce vidéo peut décoder en même temps, un par cœur
    pub lissage: u32,  // H264 : 0 sur toute l'image, 2 sans déborder d'une tranche à l'autre (chaque cœur finit la sienne seul)
    pub entropie: u32, // H264 : 0 au choix du driver (CABAC), 2 CAVLC, plus simple à relire mais plus gros
    pub tampon: f32,   // taille max d'une image, en nombre d'images moyennes
}

impl Finesse {
    pub fn pour(codec: Codec) -> Self {
        // tampon de 2 images : débit tenu à 1 % près, et une image clé ne pèse que 2 à 3 images normales.
        // Deux passes ou un preset plus lent ne rapportent rien en H264 et HEVC, un peu en AV1. Le driver cherche déjà
        // dans 4 images passées, et en prendre moins coûte 0,2 à 0,3 dB.
        let base = Self { preset: 4, passes: 0, aq: 0, tranches: 4, lissage: 2, entropie: 0, tampon: 2.0 };
        match codec {
            Codec::H264 => base,
            Codec::Hevc => Self { aq: 4, ..base },
            Codec::Av1 => Self { aq: 4, preset: 6, ..base },
        }
    }
}

type Cree = unsafe extern "system" fn(*mut nv::Fonctions) -> nv::Statut;

/// La liste des fonctions, redemandée à chaque ouverture : si un autre morceau du programme se sert de NVENC avec une autre
/// version de l'API (l'encodeur Media Foundation de NVIDIA, par exemple), le driver refuse la nôtre jusqu'à ce rappel.
fn api() -> Result<Box<nv::Fonctions>> {
    static DLL: OnceLock<Result<Cree, String>> = OnceLock::new();
    let charge = || -> Result<Cree> {
        unsafe {
            let dll = LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).context("pas de driver NVIDIA")?;
            let version = GetProcAddress(dll, s!("NvEncodeAPIGetMaxSupportedVersion")).context("NVENC absent")?;
            let cree = GetProcAddress(dll, s!("NvEncodeAPICreateInstance")).context("NVENC absent")?;
            let version: unsafe extern "system" fn(*mut u32) -> nv::Statut = std::mem::transmute(version);
            let mut v = 0;
            if version(&mut v) != 0 || v < (12 << 4 | 1) {
                bail!("driver NVIDIA trop vieux");
            }
            Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, Cree>(cree))
        }
    };
    let cree = DLL.get_or_init(|| charge().map_err(|e| format!("{e:#}"))).as_ref().map_err(|e| anyhow!("{e}"))?;
    let mut f: Box<nv::Fonctions> = Box::new(unsafe { zeroed() });
    f.version = nv::VER_LISTE;
    match unsafe { cree(&mut *f) } {
        0 => Ok(f),
        e => bail!("NVENC refuse de démarrer (erreur {e})"),
    }
}

pub struct Nvenc {
    f: Box<nv::Fonctions>,
    enc: Ptr,
    config: Box<nv::Config>,
    init: nv::Init,
    finesse: Finesse,
    ressources: Vec<Ptr>,
    tampon: Ptr,
    pret: HANDLE, // l'événement « image encodée »
    evt_ok: bool,
    idx: u32,
}
unsafe impl Send for Nvenc {} // la session peut changer de thread, tant qu'un seul s'en sert à la fois

macro_rules! nv {
    ($s:ident . $f:ident ( $($a:expr),* ) , $quoi:expr) => {{
        let f = $s.f.$f.ok_or_else(|| anyhow!("NVENC incomplet"))?;
        #[allow(unused_unsafe)]
        let r = unsafe { f($s.enc, $($a),*) };
        if r != 0 { return Err($s.erreur($quoi, r)); }
    }};
}

impl Nvenc {
    pub fn new(carte: &Carte, images: &[Nv12], d: Demande, finesse: Finesse) -> Result<Self> {
        let f = api()?;
        unsafe {
            let mut p: nv::Session = zeroed();
            p.version = nv::VER_SESSION;
            p.carte = carte.dev.as_raw();
            p.api = nv::VERSION_API;
            let mut enc = std::ptr::null_mut();
            let r = f.ouvre.ok_or_else(|| anyhow!("NVENC incomplet"))?(&mut p, &mut enc);
            // l'objet existe tout de suite : quoi qu'il arrive ensuite, Drop referme la session
            let mut e = Self { f, enc, config: Box::new(zeroed()), init: zeroed(), finesse, ressources: vec![], tampon: std::ptr::null_mut(), pret: HANDLE::default(), evt_ok: false, idx: 0 };
            if r != 0 {
                bail!("NVENC : session refusée (erreur {r})");
            }
            let codec = match d.codec {
                Codec::H264 => nv::H264,
                Codec::Hevc => nv::HEVC,
                Codec::Av1 => nv::AV1,
            };
            e.verifie(codec, d)?;
            e.prepare(codec, d)?;
            nv!(e.init(&mut e.init), "réglages refusés");
            for i in images {
                let mut r: nv::Ressource = zeroed();
                r.version = nv::VER_REG;
                r.w = i.w;
                r.h = i.h;
                r.ressource = i.tex.as_raw();
                r.format = nv::FMT_NV12;
                nv!(e.enregistre(&mut r), "texture refusée");
                e.ressources.push(r.enregistree);
            }
            let mut t: nv::Tampon = zeroed();
            t.version = nv::VER_BITS;
            nv!(e.tampon_cree(&mut t), "tampon refusé");
            e.tampon = t.tampon;
            e.pret = CreateEventW(None, false, false, None)?;
            let mut v: nv::Evt = zeroed();
            v.version = nv::VER_EVENT;
            v.evenement = e.pret.0;
            nv!(e.evt_ajoute(&mut v), "événement refusé");
            e.evt_ok = true;
            Ok(e)
        }
    }

    fn erreur(&self, quoi: &str, r: nv::Statut) -> anyhow::Error {
        let detail = match self.f.erreur {
            Some(f) if !self.enc.is_null() => unsafe {
                let p = f(self.enc);
                if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
            },
            _ => String::new(),
        };
        anyhow!("NVENC : {quoi} (erreur {r}) {detail}")
    }

    fn capacite(&self, codec: windows::core::GUID, quoi: u32) -> Result<i32> {
        let mut c: nv::Caps = unsafe { zeroed() };
        c.version = nv::VER_CAPS;
        c.quoi = quoi;
        let mut v = 0;
        nv!(self.caps(codec, &mut c, &mut v), "capacités illisibles");
        Ok(v)
    }

    fn verifie(&self, codec: windows::core::GUID, d: Demande) -> Result<()> {
        let (mut n, mut lus) = (0, 0);
        nv!(self.nb_codecs(&mut n), "liste des codecs");
        let mut liste = vec![windows::core::GUID::zeroed(); n as usize];
        nv!(self.codecs(liste.as_mut_ptr(), n, &mut lus), "liste des codecs");
        if !liste.contains(&codec) {
            bail!("cette carte n'encode pas en {:?}", d.codec);
        }
        if d.w as i32 > self.capacite(codec, nv::CAPS_LARGEUR_MAX)? || d.h as i32 > self.capacite(codec, nv::CAPS_HAUTEUR_MAX)? {
            bail!("image trop grande pour {:?}", d.codec);
        }
        if self.capacite(codec, nv::CAPS_ASYNC)? == 0 {
            bail!("NVENC sans mode asynchrone");
        }
        Ok(())
    }

    fn prepare(&mut self, codec: windows::core::GUID, d: Demande) -> Result<()> {
        let fin = self.finesse;
        let guid = nv::PRESETS[fin.preset.clamp(1, 7) - 1];
        let mut p: Box<nv::Preset> = Box::new(unsafe { zeroed() });
        p.version = nv::VER_PRESET;
        p.config.version = nv::VER_CONFIG;
        nv!(self.preset(codec, guid, nv::TUNE_ULL, &mut *p), "preset refusé");
        *self.config = p.config;
        let c = &mut *self.config;
        c.version = nv::VER_CONFIG;
        c.gop = u32::MAX; // les images clés viennent à la demande
        c.intervalle_p = 1; // pas d'images B
        c.rc.mode = nv::RC_CBR;
        c.rc.passes = fin.passes;
        c.rc.lookahead = 0;
        c.rc.bits &= !(nv::RC_AQ | nv::RC_AQ_TEMPOREL | 0xf << nv::RC_AQ_FORCE | 1 << 5);
        c.rc.bits |= nv::RC_SANS_DELAI;
        if fin.aq > 0 {
            c.rc.bits |= nv::RC_AQ | fin.aq.min(15) << nv::RC_AQ_FORCE;
        }
        // les couleurs sont écrites dans le flux : sans ça, le décodeur devine, et se trompe
        let vui = |v: &mut nv::Vui| {
            v.signal_present = 1;
            v.format = 5;
            v.plage_complete = 0;
            v.couleurs_presentes = 1;
            (v.primaires, v.transfert, v.matrice) = (1, 1, 1);
            v.restriction = 1; // « aucune image n'est réordonnée » : le décodeur rend chaque image tout de suite
        };
        unsafe {
            match d.codec {
                Codec::H264 => {
                    c.profil = nv::PROFIL_H264_HIGH;
                    let h = &mut c.codec.h264;
                    h.bits = h.bits & !nv::H264_AUD | nv::H264_REPETE_SPS;
                    h.periode_idr = u32::MAX;
                    (h.mode_tranche, h.tranches) = (3, fin.tranches.clamp(1, 32));
                    (h.sans_deblocage, h.entropie) = (fin.lissage, fin.entropie);
                    vui(&mut h.vui);
                }
                Codec::Hevc => {
                    c.profil = nv::PROFIL_HEVC_MAIN;
                    let h = &mut c.codec.hevc;
                    h.bits = h.bits & !(nv::HEVC_AUD | nv::HEVC_CHROMA_MASQUE) | nv::HEVC_REPETE_SPS | nv::HEVC_CHROMA_420;
                    h.periode_idr = u32::MAX;
                    vui(&mut h.vui);
                }
                Codec::Av1 => {
                    c.profil = nv::PROFIL_AV1_MAIN;
                    let a = &mut c.codec.av1;
                    a.bits = a.bits & !(nv::AV1_ANNEXB | nv::AV1_CHROMA_MASQUE) | nv::AV1_REPETE_SEQ | nv::AV1_CHROMA_420;
                    a.periode_idr = u32::MAX;
                    (a.primaires, a.transfert, a.matrice) = (1, 1, 1);
                    a.plage_complete = 0;
                    a.chroma_position = 1; // calée à gauche
                }
            }
        }
        let i = &mut self.init;
        i.version = nv::VER_INIT;
        i.codec = codec;
        i.preset = guid;
        i.tune = nv::TUNE_ULL;
        (i.w, i.h, i.dar_w, i.dar_h, i.w_max, i.h_max) = (d.w, d.h, d.w, d.h, d.w, d.h);
        i.asynchrone = 1;
        i.ptd = 1;
        i.config = &mut *self.config;
        self.cadence(d.debit, d.fps);
        Ok(())
    }

    fn cadence(&mut self, debit: u32, fps: u32) {
        let fps = fps.max(1);
        self.init.fps_num = fps;
        self.init.fps_den = 1;
        let rc = &mut self.config.rc;
        rc.debit_moyen = debit;
        rc.debit_max = debit;
        rc.vbv = (debit as f32 / fps as f32 * self.finesse.tampon) as u32;
        rc.vbv_depart = rc.vbv;
    }

    fn sort(&mut self, sortie: &mut dyn FnMut(Bits)) -> Result<()> {
        unsafe {
            if WaitForSingleObject(self.pret, 2000) != WAIT_OBJECT_0 {
                bail!("NVENC ne répond plus");
            }
            let mut l: nv::Lecture = zeroed();
            l.version = nv::VER_LOCK;
            l.tampon = self.tampon;
            nv!(self.lit(&mut l), "lecture ratée");
            let data = if l.donnees.is_null() { Bytes::new() } else { Bytes::copy_from_slice(std::slice::from_raw_parts(l.donnees, l.taille as usize)) };
            nv!(self.rend(self.tampon), "tampon non rendu");
            if data.is_empty() {
                bail!("NVENC a rendu une image vide");
            }
            sortie(Bits { pts: l.pts, cle: l.genre == nv::TYPE_IDR, data });
            Ok(())
        }
    }
}

impl Encodeur for Nvenc {
    fn encode(&mut self, i: usize, pts: u64, cle: bool, sortie: &mut dyn FnMut(Bits)) -> Result<()> {
        let mut b: nv::Branchement = unsafe { zeroed() };
        b.version = nv::VER_MAP;
        b.enregistree = *self.ressources.get(i).ok_or_else(|| anyhow!("image inconnue"))?;
        nv!(self.branche(&mut b), "image refusée");
        let mut p: nv::Pic = unsafe { zeroed() };
        p.version = nv::VER_PIC;
        (p.w, p.h, p.pas) = (self.init.w, self.init.h, self.init.w);
        p.drapeaux = if cle { nv::PIC_FORCE_IDR | nv::PIC_PARAMS } else { 0 };
        p.idx = self.idx;
        p.pts = pts;
        p.entree = b.branchee;
        p.sortie = self.tampon;
        p.evenement = self.pret.0;
        p.format = b.format;
        p.structure = 1;
        self.idx = self.idx.wrapping_add(1);
        let f = self.f.encode.ok_or_else(|| anyhow!("NVENC incomplet"))?;
        let r = match unsafe { f(self.enc, &mut p) } {
            0 => self.sort(sortie),
            r => Err(self.erreur("encodage refusé", r)),
        };
        nv!(self.debranche(b.branchee), "image non rendue");
        r
    }

    fn regle(&mut self, debit: u32, fps: u32) -> Result<bool> {
        self.cadence(debit, fps);
        let mut r: Box<nv::Reconf> = Box::new(unsafe { zeroed() });
        r.version = nv::VER_RECONF;
        r.init = self.init;
        nv!(self.reconfigure(&mut *r), "changement de débit refusé");
        Ok(true)
    }

    fn nom(&self) -> &'static str {
        "NVENC"
    }
}

impl Drop for Nvenc {
    fn drop(&mut self) {
        unsafe {
            if !self.enc.is_null() {
                if self.evt_ok
                    && let Some(f) = self.f.evt_retire
                {
                    let mut v: nv::Evt = zeroed();
                    v.version = nv::VER_EVENT;
                    v.evenement = self.pret.0;
                    f(self.enc, &mut v);
                }
                if let (Some(f), false) = (self.f.tampon_detruit, self.tampon.is_null()) {
                    f(self.enc, self.tampon);
                }
                if let Some(f) = self.f.oublie {
                    self.ressources.iter().for_each(|r| _ = f(self.enc, *r));
                }
                if let Some(f) = self.f.detruit {
                    f(self.enc);
                }
            }
            if !self.pret.is_invalid() {
                _ = CloseHandle(self.pret);
            }
        }
    }
}
