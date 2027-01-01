//! Une voie = une qualité (hauteur + codec) : son encodeur, son thread, et une seule place d'attente. Si l'encodeur est en
//! retard, l'image qui attendait est remplacée par la plus récente : on saute des images, on n'empile jamais.
use anyhow::Result;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::carte::{Carte, maintenant, priorite_thread};
use crate::encode::{self, Demande, Encodeur, Moteur};
use crate::peintre::{Nv12, Peintre, Reduction, Toile};
use crate::{Cle, Codec, Evenement, Image, Sortie};

const IMAGES: usize = 4; // une chez l'encodeur, une qui attend, une qu'on dessine, et une de marge
const ENTRE_CLES: u64 = 250_000;

#[derive(Clone, Copy)]
struct Travail {
    i: usize,
    pts: u64,
    pris: u64, // heure de la capture
}

#[derive(Default)]
struct Etat {
    attend: Option<Travail>,
    encode: Option<usize>,
    fin: bool,
}

struct Partage {
    etat: Mutex<Etat>,
    reveil: Condvar,
    debit: AtomicU32,
    fps: AtomicU32,
    cle: AtomicBool,
}

impl Partage {
    fn etat(&self) -> MutexGuard<'_, Etat> {
        self.etat.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Voie {
    pub cle: Cle,
    partage: Arc<Partage>,
    images: Arc<Vec<Nv12>>,
    reduction: Reduction,
    fil: Option<JoinHandle<()>>,
    suivante: usize,
    demande: bool, // une image clé est voulue
    donnee: u64,   // heure de la dernière image donnée
    sautee: bool,  // demi-cadence : la dernière image n'a pas été donnée
    derniere_cle: u64,
}

/// La taille d'image pour une hauteur demandée : jamais plus que l'écran, mêmes proportions, dimensions paires.
pub fn taille(cle: Cle, (w, h): (u32, u32)) -> (u32, u32) {
    let max_w = if cle.codec == Codec::H264 { 4096 } else { 8192 }; // limites des encodeurs
    let mut vh = cle.hauteur.clamp(64, 4320).min(h);
    if w as u64 * vh as u64 / h.max(1) as u64 > max_w {
        vh = (max_w * h as u64 / w as u64) as u32;
    }
    // le nombre pair le plus proche, sans dépasser l'écran (arrondi une seule fois : 1280,6 donne 1280, pas 1282)
    let h = h.max(1) as u64;
    let vw = ((w as u64 * vh as u64 + h) / (2 * h) * 2) as u32;
    (vw.min(w & !1).max(2), (vh & !1).max(2))
}

/// Images par seconde dans cette voie.
fn cadence(cle: Cle, fps: u32) -> u32 {
    if cle.demi && fps > 30 { fps / 2 } else { fps }
}

/// Une image sur deux. Si la suivante ne vient pas, celle qu'on a sautée part quand même : on ne reste pas sur la précédente.
fn une_sur_deux(neuve: bool, sautee: bool, depuis: u64, periode: u64) -> bool {
    if neuve { depuis >= periode * 7 / 4 } else { sautee && depuis >= periode * 5 / 2 }
}

impl Voie {
    pub fn new(carte: &Carte, cle: Cle, debit: u32, fps: u32, ecran: (u32, u32), moteur: Moteur, sortie: Sortie) -> Result<Self> {
        let (w, h) = taille(cle, ecran);
        let images = Arc::new((0..IMAGES).map(|_| Nv12::new(carte, w, h)).collect::<Result<Vec<_>>>()?);
        let partage = Arc::new(Partage { etat: Default::default(), reveil: Condvar::new(), debit: debit.into(), fps: cadence(cle, fps).into(), cle: false.into() });
        let (p, i, c) = (partage.clone(), images.clone(), carte.clone());
        let fil = std::thread::Builder::new().name(format!("encodeur {}p", cle.hauteur)).spawn(move || encodeur(&c, &p, &i, cle, moteur, &*sortie))?;
        Ok(Self { cle, partage, images, reduction: Reduction::new(carte, ecran, (w, h))?, fil: Some(fil), suivante: 0, demande: true, donnee: 0, sautee: false, derniere_cle: 0 })
    }

    pub fn regle(&self, debit: u32, fps: u32) {
        self.partage.debit.store(debit, Relaxed);
        self.partage.fps.store(cadence(self.cle, fps), Relaxed);
    }

    pub fn image_cle(&mut self) {
        self.demande = true;
    }

    /// Une image clé est due : il faut une image tout de suite, même si rien n'a bougé à l'écran.
    fn presse(&self, t: u64) -> bool {
        self.demande && t >= self.derniere_cle + ENTRE_CLES
    }

    /// Cette voie prend-elle l'image ? `neuve` : c'est son heure (elle vient de changer, ou il est temps de la répéter).
    pub fn veut(&mut self, neuve: bool, t: u64, fps: u32) -> bool {
        let depuis = t.saturating_sub(self.donnee);
        let oui = self.presse(t)
            || if cadence(self.cle, fps) == fps { neuve } else { une_sur_deux(neuve, self.sautee, depuis, 1_000_000 / fps.max(1) as u64) };
        self.sautee = !oui && (neuve || self.sautee);
        if oui {
            self.donnee = t;
        }
        oui
    }

    /// Réduit l'image et la confie à l'encodeur.
    pub fn donne(&mut self, carte: &Carte, p: &Peintre, vue: &Toile, pts: u64, pris: u64) {
        let i = {
            let e = self.partage.etat();
            let prise = |i| e.encode == Some(i) || e.attend.is_some_and(|t| t.i == i);
            let Some(i) = (0..IMAGES).map(|k| (self.suivante + k) % IMAGES).find(|&i| !prise(i)) else { return };
            i
        };
        self.suivante = (i + 1) % IMAGES;
        p.nv12(&self.reduction, vue, &self.images[i]);
        unsafe { carte.ctx.Flush() }; // la carte s'y met pendant qu'on prévient l'encodeur
        if self.presse(pris) {
            self.demande = false;
            self.derniere_cle = pris;
            self.partage.cle.store(true, Relaxed);
        }
        self.partage.etat().attend = Some(Travail { i, pts, pris });
        self.partage.reveil.notify_one();
    }
}

impl Drop for Voie {
    fn drop(&mut self) {
        self.partage.etat().fin = true;
        self.partage.reveil.notify_one();
        if let Some(f) = self.fil.take() {
            _ = f.join();
        }
    }
}

fn numero_de_flux() -> u32 {
    static N: AtomicU32 = AtomicU32::new(1);
    N.fetch_add(1, Relaxed)
}

/// Le thread d'une voie. Si l'encodeur lâche, on en ouvre un autre : nouveau flux, qui commence par une image clé.
fn encodeur(carte: &Carte, p: &Partage, images: &[Nv12], cle: Cle, moteur: Moteur, sortie: &(dyn Fn(Evenement) + Send + Sync)) {
    let _priorite = priorite_thread();
    let (w, h) = (images[0].w, images[0].h);
    let mut ouvert: Option<(Box<dyn Encodeur>, u32, u32, u32)> = None; // encodeur, n° de flux, débit, images/s
    let mut seq = 0;
    let mut heures: VecDeque<(u64, u64)> = VecDeque::new(); // pts -> heure de capture
    let mut reessaie = 0;
    loop {
        if ouvert.is_none() && maintenant() >= reessaie {
            let (debit, fps) = (p.debit.load(Relaxed), p.fps.load(Relaxed));
            match encode::ouvre(carte, images, Demande { codec: cle.codec, w, h, fps, debit }, moteur, None) {
                Ok(e) => {
                    ouvert = Some((e, numero_de_flux(), debit, fps));
                    seq = 0;
                    heures.clear();
                    p.cle.store(true, Relaxed);
                }
                Err(e) => {
                    eprintln!("encodeur {}p {:?} : {e:#}", cle.hauteur, cle.codec);
                    reessaie = maintenant() + 1_000_000;
                }
            }
        }
        let t = {
            let mut e = p.etat();
            e.encode = None;
            loop {
                if e.fin {
                    return;
                }
                if let Some(t) = e.attend.take() {
                    e.encode = Some(t.i);
                    break t;
                }
                e = p.reveil.wait_timeout(e, Duration::from_secs(1)).unwrap_or_else(|x| x.into_inner()).0;
            }
        };
        let Some((e, flux, debit, fps)) = &mut ouvert else { continue };
        let voulu = (p.debit.load(Relaxed), p.fps.load(Relaxed));
        if voulu != (*debit, *fps) {
            (*debit, *fps) = voulu;
            if !matches!(e.regle(voulu.0, voulu.1), Ok(true)) {
                ouvert = None; // cet encodeur ne sait pas changer en marche : on le refait
                continue;
            }
        }
        heures.push_back((t.pts, t.pris));
        let r = e.encode(t.i, t.pts, p.cle.swap(false, Relaxed), &mut |b| {
            while heures.front().is_some_and(|x| x.0 < b.pts) {
                heures.pop_front();
            }
            let pris = heures.pop_front().map_or(t.pris, |x| x.1);
            if seq == 0 && !b.cle {
                return; // un flux commence toujours par une image clé
            }
            sortie(Evenement::Image(Image {
                cle,
                flux: *flux,
                seq,
                image_cle: b.cle,
                w: w as u16,
                h: h as u16,
                pts_us: b.pts,
                encode_us: maintenant().saturating_sub(pris) as u32,
                data: b.data,
            }));
            seq += 1;
        });
        if let Err(e) = r {
            eprintln!("encodeur {}p {:?} : {e:#}", cle.hauteur, cle.codec);
            ouvert = None;
            reessaie = maintenant() + 200_000;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailles() {
        let t = |hauteur, codec, e| taille(Cle { hauteur, codec, demi: false, lent: false }, e);
        assert_eq!(t(1080, Codec::H264, (2560, 1440)), (1920, 1080));
        assert_eq!(t(1440, Codec::Hevc, (1920, 1080)), (1920, 1080));
        assert_eq!(t(720, Codec::Av1, (1366, 768)), (1280, 720));
        assert_eq!(t(1440, Codec::H264, (1366, 768)), (1366, 768));
        assert_eq!(t(540, Codec::H264, (3440, 1440)), (1290, 540));
        assert_eq!(t(1440, Codec::H264, (5120, 1440)), (4096, 1152));
        assert_eq!(t(1440, Codec::Hevc, (5120, 1440)), (5120, 1440));
        assert_eq!(t(1080, Codec::H264, (1081, 1921)), (608, 1080));
        assert_eq!(t(540, Codec::H264, (2560, 1440)), (960, 540));
    }

    #[test]
    fn demi_cadence() {
        let c = |demi, fps| cadence(Cle { hauteur: 720, codec: Codec::H264, demi, lent: false }, fps);
        assert_eq!((c(false, 60), c(true, 60), c(true, 30)), (60, 30, 30));
        // 60 images par seconde avec 3 ms de gigue : exactement une sur deux
        let (mut donnee, mut prises) = (0, 0);
        for n in 1..=600u64 {
            let t = n * 16_667 + n * 7919 % 3000;
            if une_sur_deux(true, true, t - donnee, 16_666) {
                donnee = t;
                prises += 1;
            }
        }
        assert_eq!(prises, 300);
        assert!(!une_sur_deux(false, true, 33_000, 16_666)); // la suivante arrive, on l'attend
        assert!(une_sur_deux(false, true, 42_000, 16_666)); // elle n'est pas venue
        assert!(!une_sur_deux(false, false, 90_000, 16_666)); // rien de nouveau à montrer
    }
}
