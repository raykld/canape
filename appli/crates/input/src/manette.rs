//! La manette d'un invité, dans son propre thread : la brancher peut prendre du temps, ça ne doit figer personne.
//!
//! Le piège de l'ancienne version (la manette fantôme) : le driver oublie les demandes de débranchement, et même la
//! fermeture de la connexion, tant que Windows n'a pas fini de créer la manette. Elle apparaît donc quand même, sans
//! personne pour la retirer, et garde une des 4 places XInput. D'où `Prise` : on attend qu'elle existe, puis on débranche.
use crate::bus::{Bus, Panne, Rapport, Signal, Suivi, Vibrations};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED, WIN32_ERROR};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForMultipleObjects,
};

pub type Vibreur = Arc<dyn Fn(u8, u8) + Send + Sync>;

/// XInput ne gère que 4 manettes en tout.
const PLACES: usize = 4;
static PRISES: Mutex<usize> = Mutex::new(0);
/// Ce que voit le jeu : des manettes PS4 au lieu de manettes Xbox. Celles déjà branchées se rebranchent.
pub static PS4: AtomicBool = AtomicBool::new(false);
/// Un appui (ou un relâchement) dure au moins ça côté jeu : à 30 images/s, il ne lit la manette que toutes les 33 ms.
const TENUE: Duration = Duration::from_millis(45);
/// Quand les appuis s'entassent, on rattrape le retard : assez pour un jeu à 60 images/s.
const TENUE_COURTE: Duration = Duration::from_millis(20);
/// On renvoie le dernier état de temps en temps : Windows perd parfois les premiers.
const RAPPEL: Duration = Duration::from_millis(250);
/// Au-delà, on débranche et on recommence. Large, parce que la toute première fois Windows installe la manette.
const PATIENCE: Duration = Duration::from_secs(15);

/// Ordre "standard" du navigateur -> bits XInput. 6 et 7 sont les gâchettes, analogiques.
const BITS: [u16; 17] = [
    0x1000, 0x2000, 0x4000, 0x8000, 0x0100, 0x0200, 0, 0, 0x0020, 0x0010, 0x0040, 0x0080, 0x0001, 0x0002, 0x0004, 0x0008, 0x0400,
];
const LT: usize = 6;
/// À partir d'où une gâchette compte comme appuyée (le seuil de XInput).
const SEUIL: u8 = 30;

pub fn phrase(p: Panne) -> String {
    match p {
        Panne::Absent => "Le driver des manettes (ViGEmBus) n'est pas installé : les invités n'auront pas de manette.".into(),
        Panne::Bloque(e) => format!("Le driver des manettes (ViGEmBus) ne répond pas (erreur Windows {e})."),
        Panne::TropVieux => "Le driver des manettes (ViGEmBus) n'a pas la bonne version : réinstalle-le.".into(),
    }
}

/// Un bouton qui ne perd pas les appuis brefs. Le réseau peut livrer appui et relâchement d'un coup : si on les passait
/// tels quels, le jeu ne verrait rien. On les rejoue donc dans l'ordre, chacun restant visible au moins `TENUE`.
/// Un appui passe toujours tout de suite s'il n'y en a pas d'autre en attente.
#[derive(Clone, Copy, Default)]
struct Bouton {
    montre: bool,            // ce que voit le jeu
    reste: u8,               // changements en attente (un sur deux est un appui)
    depuis: Option<Instant>, // dernier changement montré
}
impl Bouton {
    fn voulu(&self) -> bool {
        self.montre ^ (self.reste % 2 == 1)
    }
    fn recoit(&mut self, appui: bool) {
        if appui != self.voulu() {
            // au-delà de 3 appuis en retard on en saute : mieux vaut suivre que tout rejouer
            self.reste = if self.reste >= 6 { self.reste - 1 } else { self.reste + 1 };
        }
    }
    /// Avance si c'est l'heure ; rend le temps avant le prochain changement, s'il en reste un.
    fn avance(&mut self, t: Instant) -> Option<Duration> {
        let attente = |b: &Self| {
            let tenue = if b.reste > 3 { TENUE_COURTE } else { TENUE };
            tenue.saturating_sub(b.depuis.map_or(tenue, |d| t.duration_since(d)))
        };
        if self.reste > 0 && attente(self).is_zero() {
            self.montre = !self.montre;
            self.reste -= 1;
            self.depuis = Some(t);
        }
        (self.reste > 0).then(|| attente(self))
    }
}

/// Ce que l'invité veut, à jour. Taille fixe : un invité qui inonde ne remplit rien.
#[derive(Default)]
struct Voulu {
    fin: bool,
    branchee: bool,
    boutons: [Bouton; 17],
    gachettes: [u8; 2],
    cretes: [u8; 2], // le plus fort de l'appui en cours, montré tant qu'on prolonge un appui bref
    axes: [i16; 4],
}
impl Voulu {
    fn recoit(&mut self, bits: u32, gachettes: [u8; 2], axes: [i16; 4]) {
        self.branchee = true;
        self.axes = axes;
        for (i, b) in self.boutons.iter_mut().enumerate() {
            let Some(g) = i.checked_sub(LT).filter(|g| *g < 2) else {
                b.recoit(bits >> i & 1 == 1);
                continue;
            };
            let v = gachettes[g];
            if v >= SEUIL {
                self.cretes[g] = if self.gachettes[g] >= SEUIL { self.cretes[g].max(v) } else { v };
            }
            self.gachettes[g] = v;
            b.recoit(v >= SEUIL);
        }
    }
    /// Ce qu'il faut montrer au jeu maintenant, et dans combien de temps ça change tout seul.
    fn rapport(&mut self, t: Instant) -> (Rapport, Option<Duration>) {
        let mut r = Rapport { axes: self.axes, ..Default::default() };
        let mut suite = None;
        for (b, bit) in self.boutons.iter_mut().zip(BITS) {
            if let Some(d) = b.avance(t) {
                suite = Some(suite.map_or(d, |s: Duration| s.min(d)));
            }
            if b.montre {
                r.boutons |= bit;
            }
        }
        let g = |i: usize| match (self.boutons[LT + i].montre, self.gachettes[i]) {
            (true, v) if v < SEUIL => self.cretes[i], // déjà relâchée, mais le jeu n'a pas eu le temps de la voir
            (false, v) if v >= SEUIL => 0,            // réappuyée, mais le jeu doit d'abord voir le relâchement
            (_, v) => v,
        };
        (r.lt, r.rt) = (g(0), g(1));
        (r, suite)
    }
}

struct Partage {
    voulu: Mutex<Voulu>,
    vibreur: Mutex<Option<Vibreur>>,
    reveil: Signal,
}
fn verrou<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
impl Partage {
    fn voulue(&self) -> bool {
        let v = verrou(&self.voulu);
        v.branchee && !v.fin
    }
    /// Dort, sauf si on n'a plus besoin de la manette.
    fn patiente(&self, d: Duration) {
        let fin = Instant::now() + d;
        while self.voulue() && let Some(reste) = fin.checked_duration_since(Instant::now()).filter(|r| !r.is_zero()) {
            attends(&[self.reveil.0], reste);
        }
    }
}

fn attends(h: &[HANDLE], d: Duration) {
    let ms = d.as_micros().div_ceil(1000).min(u32::MAX as u128) as u32; // Duration::MAX = sans limite
    if unsafe { WaitForMultipleObjects(h, false, ms) } == WAIT_FAILED {
        sleep(Duration::from_millis(10)); // ne devrait pas arriver ; au moins on ne tourne pas à vide
    }
}

pub struct Manette {
    p: Arc<Partage>,
    lancee: bool,
}
impl Manette {
    pub fn new() -> Self {
        let p = Partage { voulu: Default::default(), vibreur: Mutex::new(None), reveil: Signal::new(false) };
        Manette { p: Arc::new(p), lancee: false }
    }
    /// Nouvel état. Le premier branche la manette.
    pub fn etat(&mut self, bits: u32, gachettes: [u8; 2], axes: [i16; 4]) {
        verrou(&self.p.voulu).recoit(bits, gachettes, axes);
        if !self.lancee {
            let p = self.p.clone();
            self.lancee = std::thread::Builder::new().name("manette".into()).spawn(move || vie(&p)).is_ok();
        }
        self.p.reveil.sonne();
    }
    pub fn debranche(&self) {
        *verrou(&self.p.voulu) = Voulu::default();
        self.p.reveil.sonne();
    }
    pub fn vibreur(&self, f: Vibreur) {
        *verrou(&self.p.vibreur) = Some(f);
    }
}
impl Drop for Manette {
    fn drop(&mut self) {
        verrou(&self.p.voulu).fin = true;
        self.p.reveil.sonne();
    }
}

/// Une des 4 places XInput.
struct Place;
impl Place {
    fn prend() -> Option<Place> {
        let mut n = verrou(&PRISES);
        (*n < PLACES).then(|| {
            *n += 1;
            Place
        })
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        *verrou(&PRISES) -= 1;
    }
}

/// Le thread d'une manette. Il reste le même quand l'invité débranche et rebranche la sienne.
fn vie(p: &Partage) {
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) }; // le jeu occupe souvent tout le processeur
    let mut echecs = 0;
    loop {
        while !p.voulue() {
            if verrou(&p.voulu).fin {
                return;
            }
            attends(&[p.reveil.0], Duration::MAX);
        }
        let Some(_place) = Place::prend() else {
            p.patiente(Duration::from_millis(200));
            continue;
        };
        match Prise::branche(p) {
            Ok(m) => {
                echecs = 0;
                joue(p, &m);
            }
            Err(e) => {
                if echecs == 0 && p.voulue() {
                    eprintln!("Manette pas encore branchée : {e}");
                }
                echecs = (echecs + 1).min(4);
                p.patiente(Duration::from_millis(300u64 << echecs)); // jusqu'à 4,8 s
            }
        }
    }
}

/// Une manette branchée, avec sa propre connexion au driver.
struct Prise {
    bus: Bus,
    no: u32,
    ps4: bool,
}
impl Prise {
    /// Rend la main quand le jeu peut la voir.
    fn branche(p: &Partage) -> Result<Prise, String> {
        let bus = Bus::ouvre().map_err(phrase)?;
        let ps4 = PS4.load(Relaxed);
        let no = bus.branche(ps4).map_err(|e| format!("refusée par le driver (erreur Windows {})", e.0))?;
        let m = Prise { bus, no, ps4 }; // à partir d'ici, elle sera débranchée quoi qu'il arrive
        let debut = Instant::now();
        loop {
            match m.suivi() {
                Ok(Suivi::Prete(_)) => return Ok(m),
                Ok(s) if !p.voulue() || debut.elapsed() > PATIENCE => return Err(format!("Windows ne la prend pas ({s:?})")),
                Ok(_) => sleep(Duration::from_millis(3)),
                Err(e) => return Err(format!("erreur Windows {}", e.0)),
            }
        }
    }
    /// Une PS4 n'a pas de place XInput, et le driver ne sait pas dire où elle en est : elle existe dès qu'elle prend un état.
    fn suivi(&self) -> Result<Suivi, WIN32_ERROR> {
        match self.ps4 {
            false => self.bus.suivi(self.no),
            true => Ok(if self.envoie(Rapport::default()) { Suivi::Prete(0) } else { Suivi::Absente }),
        }
    }
    /// Le driver refuse un état quand Windows n'a pas encore redemandé la suite : ça se règle en moins d'une milliseconde.
    fn envoie(&self, r: Rapport) -> bool {
        (0..5).any(|i| {
            if i > 0 {
                sleep(Duration::from_micros(300));
            }
            self.bus.rapport(self.no, self.ps4, r).is_ok()
        })
    }
}
impl Drop for Prise {
    fn drop(&mut self) {
        let debut = Instant::now();
        while self.suivi() == Ok(Suivi::Absente) && debut.elapsed() < Duration::from_secs(60) {
            sleep(Duration::from_millis(3)); // pas encore créée : la débrancher maintenant en ferait un fantôme
        }
        // trois fois plutôt qu'une, et le temps que XInput rende la place ; fermer la connexion la débranche encore
        for _ in 0..3 {
            self.bus.debranche(self.no);
            sleep(Duration::from_millis(30));
        }
    }
}

fn joue(p: &Partage, m: &Prise) {
    // tant que rien n'a bougé, Windows montre des joysticks un peu poussés (10 %), et le driver ignore un état égal au
    // sien : un tout petit mouvement d'abord, et le vrai repos est pris en compte
    if !m.ps4 && m.envoie(Rapport { axes: [1, 1, 1, 1], ..Default::default() }) {
        sleep(Duration::from_millis(12));
    }
    let mut vib = Vibrations::new(&m.bus, m.no, m.ps4);
    let (mut envoye, mut quand, mut rates) = (None, Instant::now(), 0);
    let mut moteurs = (0, 0);
    let vibre = |m: (u8, u8)| {
        let f = verrou(&p.vibreur).clone();
        if let Some(f) = f {
            f(m.0, m.1);
        }
    };
    loop {
        let (r, suite) = {
            let mut v = verrou(&p.voulu);
            if v.fin || !v.branchee || m.ps4 != PS4.load(Relaxed) {
                break;
            }
            v.rapport(Instant::now())
        };
        let mut attente = suite.unwrap_or(RAPPEL).min(RAPPEL);
        if envoye != Some(r) || quand.elapsed() >= RAPPEL {
            if m.envoie(r) {
                (envoye, quand, rates) = (Some(r), Instant::now(), 0);
            } else {
                rates += 1;
                if rates > 400 {
                    return; // 2 s sans réponse (driver redémarré, sortie de veille) : on rebranche
                }
                attente = Duration::from_millis(5);
            }
        }
        let signaux = [p.reveil.0, vib.signal.0];
        attends(&signaux[..1 + vib.active() as usize], attente);
        if vib.prete() && let Some(v) = vib.lis() && v != moteurs {
            moteurs = v;
            vibre(v);
        }
    }
    if moteurs != (0, 0) {
        vibre((0, 0));
    }
    // tout au repos avant de débrancher : certains jeux gardent le dernier état vu
    if m.envoie(Rapport::default()) {
        sleep(TENUE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fait défiler le temps et rend ce que voit un jeu qui lit la manette toutes les `pas` ms.
    fn vu(v: &mut Voulu, t0: Instant, de: u64, a: u64, pas: usize) -> Vec<Rapport> {
        (de..a).step_by(pas).map(|ms| v.rapport(t0 + Duration::from_millis(ms)).0).collect()
    }
    fn appuis(l: &[Rapport], bit: u16) -> usize {
        l.windows(2).filter(|w| w[0].boutons & bit == 0 && w[1].boutons & bit != 0).count()
            + (l[0].boutons & bit != 0) as usize
    }

    #[test]
    fn appui_bref_visible() {
        let (mut v, t) = (Voulu::default(), Instant::now());
        for (n, pas) in [(1, 33), (2, 33), (3, 16)] {
            // n appuis sur A arrivent d'un coup, puis plus rien ; le jeu lit toutes les `pas` ms
            for i in 0..2 * n {
                v.recoit((i + 1) % 2, [0; 2], [0; 4]);
            }
            let l = vu(&mut v, t + Duration::from_secs(n as u64), 0, 400, pas);
            assert_eq!(appuis(&l, 0x1000), n as usize);
            assert_eq!(l.last().unwrap().boutons, 0);
        }
    }
    #[test]
    fn appui_normal_sans_retard() {
        let (mut v, t) = (Voulu::default(), Instant::now());
        v.rapport(t);
        v.recoit(1, [0; 2], [5, 0, 0, 0]);
        let (r, suite) = v.rapport(t + Duration::from_millis(1));
        assert_eq!((r.boutons, r.axes[0], suite), (0x1000, 5, None));
        v.recoit(0, [0; 2], [0; 4]);
        assert_eq!(v.rapport(t + Duration::from_millis(60)).0, Rapport::default());
    }
    #[test]
    fn gachette_breve_et_inondation() {
        let (mut v, t) = (Voulu::default(), Instant::now());
        v.recoit(0, [200, 0], [0; 4]);
        v.recoit(0, [255, 0], [0; 4]);
        v.recoit(0, [3, 0], [0; 4]);
        assert_eq!(v.rapport(t).0.lt, 255);
        assert_eq!(v.rapport(t + TENUE).0.lt, 3);
        // une course : la gâchette suit sans retard
        for (i, g) in [40, 90, 180, 31].into_iter().enumerate() {
            v.recoit(0, [g, 0], [0; 4]);
            assert_eq!(v.rapport(t + TENUE * (2 + i as u32)).0.lt, g);
        }
        // 100 000 changements d'un coup : on finit sur le bon état, vite
        for i in 0..100_001u32 {
            v.recoit(i % 2 * 0x1FFFF, [(i % 2 * 255) as u8; 2], [i as i16; 4]);
        }
        let t = t + Duration::from_secs(1);
        let l = vu(&mut v, t, 0, 300, 5);
        assert_eq!(*l.last().unwrap(), Rapport { axes: [100_000u32 as i16; 4], ..Default::default() });
    }
}
