//! Le son du PC pour les invités : tout sauf le vocal (sinon ils s'entendraient en écho), ou un seul programme.
//! Paquets Opus de 10 ms, 48 kHz stéréo. L'encodeur est en Rust pur, au niveau de libopus : rien à compiler en C.
mod capture;
mod programmes;
mod voie;
#[cfg(test)]
mod essais;

use anyhow::{Context, Result, anyhow};
use bytes::Bytes;
use capture::{Capteur, Cible, Com, Signal};
use opus_pure::{Application, OpusEncoder, Signal as Genre};
use programmes::{Poignee, VOCAUX, Vocaux};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};
use voie::{MUET, Trame, Voies};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, WaitForMultipleObjects, WaitForSingleObject};
use windows::core::w;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub pid: u32,
    pub nom: String,
}

/// Les programmes qui ont du son, ceux qui jouent d'abord. Sans doublon, et sans Canapé.
pub fn apps() -> Vec<App> {
    programmes::apps()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choix {
    ToutSaufVocal,
    App(u32),
}

/// `seq` monte de 1 en 1 à chaque paquet envoyé. Pendant un silence rien ne part : `pts_us` saute, pas `seq`.
/// `pts_us` : QueryPerformanceCounter en microsecondes, l'heure où le son a été joué.
#[derive(Clone, Debug)]
pub struct Paquet {
    pub seq: u32,
    pub pts_us: u64,
    pub opus: Bytes,
}

#[derive(Clone, Debug)]
pub enum Evenement {
    Paquet(Paquet),
    /// Le plus fort des 200 dernières ms : 0 = rien, 1 = à fond (amplitude, pas des décibels).
    Niveau(f32),
    Arret(String),
}

/// Le vocal peut arriver, partir ou redémarrer.
const TOURNEE: Duration = Duration::from_secs(2);
/// Combien de temps on insiste quand Windows ne donne plus de son.
const PATIENCE: Duration = Duration::from_secs(15);
/// bit/s du son envoye, modifiable en pleine partie.
static DEBIT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(128_000);
pub fn debit(bps: i32) {
    DEBIT.store(bps.clamp(32_000, 256_000), std::sync::atomic::Ordering::Relaxed);
}
/// Après 200 ms de silence, on arrête d'envoyer.
const TRAMES_MUETTES: u32 = 20;

struct Partage {
    stop: Signal,
    ordre: Signal, // une nouvelle voie est prête
    casse: Signal, // la voie en cours ne marche plus
    exclu: Mutex<Option<String>>,
}

enum Ordre {
    Voie(Capteur),
    Fin(String),
}

/// La capture en cours. La jeter l'arrête, et `sortie` n'est plus appelée ensuite.
pub struct Son {
    p: Arc<Partage>,
    fil: Option<JoinHandle<()>>,
}

impl Son {
    pub fn demarre(choix: Choix, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> Result<Son> {
        Self::avec(choix, VOCAUX, sortie)
    }
    fn avec(choix: Choix, vocaux: Vocaux, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> Result<Son> {
        let p = Arc::new(Partage { stop: Signal::new(true)?, ordre: Signal::new(false)?, casse: Signal::new(false)?, exclu: Mutex::new(None) });
        let (ordres, recus) = mpsc::channel();
        let (pret, attend) = mpsc::sync_channel(1);
        let mut son = Son { p: p.clone(), fil: None }; // à partir d'ici, une erreur arrête aussi la vigie
        let q = p.clone();
        Builder::new().name("vigie-son".into()).spawn(move || vigie(&q, choix, vocaux, ordres, pret))?;
        attend.recv().context("la capture du son s'est arrêtée")??;
        son.fil = Some(Builder::new().name("son".into()).spawn(move || encode(&p, recus, sortie))?);
        Ok(son)
    }
    /// Le nom du vocal exclu en ce moment, s'il y en a un.
    pub fn exclu(&self) -> Option<String> {
        self.p.exclu.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
impl Drop for Son {
    fn drop(&mut self) {
        self.p.stop.sonne();
        if let Some(f) = self.fil.take() && f.thread().id() != std::thread::current().id() {
            let _ = f.join();
        }
    }
}

/// Le thread passe devant le jeu, qui occupe souvent tout le processeur.
struct Priorite(Option<HANDLE>);
impl Priorite {
    fn audio() -> Self {
        let mut tache = 0;
        Priorite(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut tache) }.ok())
    }
}
impl Drop for Priorite {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
        }
    }
}

/// Attend qu'un des signaux sonne ; rend son numéro.
fn attends(h: &[HANDLE], d: Duration) -> Option<usize> {
    let r = unsafe { WaitForMultipleObjects(h, false, d.as_millis() as u32) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    (r < h.len()).then_some(r)
}

/// Choisit quoi écouter et prépare la capture, à part : ça prend du temps, et le son ne doit pas attendre.
fn vigie(p: &Partage, choix: Choix, vocaux: Vocaux, ordres: mpsc::Sender<Ordre>, pret: mpsc::SyncSender<Result<()>>) {
    let _com = Com::new();
    let mut pret = Some(pret);
    let mut actuelle: Option<Cible> = None;
    let mut ouverte = Instant::now();
    let mut panne: Option<(Instant, String)> = None; // depuis quand, et quoi
    let mut poignee = None; // le programme à surveiller
    let mut nom = String::new();
    let fin = |t: String| {
        let _ = ordres.send(Ordre::Fin(t));
        p.ordre.sonne();
    };
    if let Choix::App(pid) = choix {
        if !programmes::existe(pid) {
            let _ = pret.take().map(|r| r.send(Err(anyhow!("Ce programme n'est plus ouvert."))));
            return;
        }
        nom = programmes::nom(pid).unwrap_or_else(|| "Le programme".into());
        poignee = Poignee::guette(pid).ok(); // refusé si le jeu est protégé : on regardera de temps en temps
    }
    loop {
        let (cible, exclu) = match choix {
            Choix::App(pid) => (Cible::Seul(pid), None),
            Choix::ToutSaufVocal => {
                let avant = match actuelle { Some(Cible::Sauf(pid)) => Some(pid), _ => None };
                programmes::vocal(vocaux, avant).map_or((Cible::Sauf(std::process::id()), None), |(pid, nom)| (Cible::Sauf(pid), Some(nom.to_string())))
            }
        };
        if actuelle != Some(cible) {
            match Capteur::ouvre(cible) {
                Ok(c) => {
                    if let (Cible::Sauf(pid), Choix::ToutSaufVocal) = (cible, choix) {
                        // tant qu'on le guette, son numéro ne peut pas passer à un autre programme
                        poignee = exclu.as_ref().and_then(|_| Poignee::guette(pid).ok());
                    }
                    *p.exclu.lock().unwrap_or_else(|e| e.into_inner()) = exclu;
                    (actuelle, ouverte) = (Some(cible), Instant::now());
                    let _ = ordres.send(Ordre::Voie(c));
                    p.ordre.sonne();
                    if let Some(r) = pret.take() {
                        let _ = r.send(Ok(()));
                    }
                }
                Err(e) => {
                    if let Some(r) = pret.take() {
                        let _ = r.send(Err(e));
                        return;
                    }
                    panne.get_or_insert((Instant::now(), String::new())).1 = e.to_string();
                }
            }
        }
        if let Some((depuis, quoi)) = &panne && depuis.elapsed() > PATIENCE {
            return fin(format!("Windows ne donne plus le son ({quoi})."));
        }
        let mut h = vec![p.stop.0, p.casse.0];
        h.extend(poignee.as_ref().map(|h: &Poignee| h.0));
        match (attends(&h, if panne.is_some() { TOURNEE / 4 } else { TOURNEE }), choix) {
            (Some(0), _) => return,
            (Some(1), _) => {
                actuelle = None; // on rouvre, tout de suite la première fois
                if panne.is_some() && attends(&h[..1], TOURNEE / 4) == Some(0) {
                    return;
                }
                panne.get_or_insert((Instant::now(), "capture coupée".into()));
            }
            (Some(_), Choix::ToutSaufVocal) => poignee = None, // le vocal vient de se fermer : on revoit tout de suite
            (Some(_), Choix::App(_)) => return fin(format!("{nom} est fermé, il n'y a plus de son à envoyer.")),
            (None, Choix::App(pid)) if poignee.is_none() && !programmes::existe(pid) => return fin(format!("{nom} est fermé, il n'y a plus de son à envoyer.")),
            (None, _) => {
                if actuelle.is_some() && ouverte.elapsed() > TOURNEE * 2 {
                    panne = None;
                }
            }
        }
    }
}

/// Le thread du son : lit, mélange les voies pendant un changement, encode.
fn encode(p: &Partage, ordres: mpsc::Receiver<Ordre>, sortie: impl Fn(Evenement)) {
    let (_com, _priorite) = (Com::new(), Priorite::audio());
    let mut enc = match Encodeur::new() {
        Ok(e) => e,
        Err(e) => return sortie(Evenement::Arret(format!("Son impossible : {e}"))),
    };
    let mut voies = Voies::default();
    let (mut crete, mut dit) = (0f32, Instant::now());
    'tout: loop {
        let mut h = vec![p.stop.0, p.ordre.0];
        h.extend(voies.signaux());
        attends(&h, Duration::from_millis(10));
        if unsafe { WaitForSingleObject(p.stop.0, 0) } == WAIT_OBJECT_0 {
            break;
        }
        while let Ok(o) = ordres.try_recv() {
            match o {
                Ordre::Voie(c) => voies.ajoute(c),
                Ordre::Fin(t) => {
                    sortie(Evenement::Arret(t));
                    break 'tout;
                }
            }
        }
        if voies.remplis().is_err() {
            p.casse.sonne();
        }
        while let Some(t) = voies.prochaine() {
            crete = crete.max(t.crete());
            if let Some(q) = enc.passe(t) {
                sortie(Evenement::Paquet(q));
            }
        }
        if dit.elapsed() >= Duration::from_millis(200) {
            sortie(Evenement::Niveau(crete.min(1.)));
            (crete, dit) = (0., Instant::now());
        }
    }
}

struct Encodeur {
    enc: OpusEncoder,
    seq: u32,
    pts: u64,
    muettes: u32,
    tampon: [u8; 1500],
}
impl Encodeur {
    fn new() -> Result<Self> {
        // faible latence : 2,5 ms d'avance au lieu de 6,5, et toujours le codeur "musique"
        let mut enc = OpusEncoder::new(48_000, 2, Application::RestrictedLowDelay).map_err(|e| anyhow!("{e}"))?;
        enc.signal_type = Some(Genre::Music);
        enc.complexity = 10;
        Ok(Encodeur { enc, seq: 0, pts: 0, muettes: TRAMES_MUETTES, tampon: [0; 1500] })
    }
    /// Rien pendant un silence. L'encodeur a déjà vu 200 ms de silence avant la pause, donc la reprise est propre.
    fn passe(&mut self, t: Trame) -> Option<Paquet> {
        self.muettes = if t.crete() < MUET { self.muettes + 1 } else { 0 };
        if self.muettes > TRAMES_MUETTES {
            self.muettes = TRAMES_MUETTES;
            return None;
        }
        self.enc.bitrate_bps = DEBIT.load(std::sync::atomic::Ordering::Relaxed);
        let n = self.enc.encode(&t.son, voie::TRAME, &mut self.tampon).ok()?;
        self.pts = (t.heure.max(0) as u64 / 10).max(self.pts + 1);
        self.seq = self.seq.wrapping_add(1);
        Some(Paquet { seq: self.seq.wrapping_sub(1), pts_us: self.pts, opus: Bytes::copy_from_slice(&self.tampon[..n]) })
    }
}
