//! Le son capté, remis sur une ligne de temps continue et découpé en trames de 10 ms.
//!
//! Chaque fois qu'un programme écouté ouvre ou ferme un flux (une notification, une vidéo...), Windows refait sa
//! tuyauterie : il manque 5 à 60 ms de son, plus 30 ms de zéros si la sortie a un effet genre surround virtuel.
//! Les potes n'ont que 20 à 40 ms d'avance, donc on bouche ces trous ici, tout de suite.
use crate::capture::Capteur;
use anyhow::Result;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// 10 ms à 48 kHz, par canal.
pub const TRAME: usize = 480;
/// Sous le dernier bit d'un CD, c'est du silence.
pub const MUET: f32 = 2e-5;
/// 200 ms : plus long, ce n'est plus un trou mais une pause, on n'invente plus rien.
const PAUSE: usize = 9_600;
/// 5 ms, pour revenir d'un trou au vrai son.
const FONDU: usize = 240;
/// 150 ms gardées en mémoire, pour continuer un son coupé ou comparer deux captures.
const PASSE: usize = 7_200;
/// Une nouvelle capture commence par des zéros, le temps que les effets de Windows se remplissent.
const CHAUFFE: Duration = Duration::from_millis(150);

/// L'heure en 100 ns, sur l'horloge des captures (QueryPerformanceCounter).
pub fn maintenant() -> i64 {
    let (mut t, mut f) = (0, 0);
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (t as i128 * 10_000_000 / f.max(1) as i128) as i64
}
fn duree(trames: usize) -> i64 {
    trames as i64 * 10_000_000 / 48_000
}
fn trames(duree: i64) -> usize {
    (duree.max(0) as usize * 48 + 5_000) / 10_000
}

/// Où `motif` ressemble le plus à un bout de `dans`, plutôt vers `centre` si ça se vaut : (ressemblance, position).
fn cherche(motif: &[f32], dans: &[f32], centre: usize) -> (f32, usize) {
    let n = motif.len();
    let force = |s: &[f32]| s.iter().map(|v| (v * v) as f64).sum::<f64>();
    let (fm, mut f) = (force(motif), dans.get(..n).map_or(0., force));
    let mut mieux = (0., centre);
    if fm < (MUET * MUET) as f64 * n as f64 {
        return mieux; // du silence, ça ressemble à tout
    }
    for (i, w) in dans.windows(n).enumerate() {
        let p: f32 = motif.iter().zip(w).map(|(a, b)| a * b).sum();
        let note = p / (fm * f.max(0.) + 1e-20).sqrt() as f32 - 0.01 * i.abs_diff(centre) as f32 / n as f32;
        if note > mieux.0 {
            mieux = (note, i);
        }
        if let Some(v) = dans.get(i + n) {
            f += (v * v - w[0] * w[0]) as f64; // la fenêtre avance d'un cran
        }
    }
    mieux
}

/// `heure` en 100 ns.
pub struct Trame {
    pub heure: i64,
    pub son: [f32; TRAME * 2],
}
impl Trame {
    pub fn crete(&self) -> f32 {
        self.son.iter().fold(0f32, |m, v| m.max(v.abs()))
    }
}

/// Le son reçu d'une capture et pas encore envoyé, trous bouchés.
struct File {
    son: VecDeque<f32>,
    heure: i64,       // de la première trame de `son`
    decalage: i64,    // à ajouter aux heures de Windows pour être calé sur la capture d'avant
    delai: i64,       // ce que met un morceau à arriver, en ce moment
    passe: Vec<f32>,  // les dernières 150 ms, au moins
    boucle: Vec<f32>, // ce qu'on répète dans un trou
    trou: usize,      // depuis la coupure, 0 si tout va bien
    vrai: usize,      // vrai son reçu depuis
}
impl Default for File {
    fn default() -> Self {
        File { son: VecDeque::new(), heure: 0, decalage: 0, delai: 0, passe: vec![0.; PASSE * 2], boucle: vec![], trou: PAUSE, vrai: 0 }
    }
}
impl File {
    fn trames(&self) -> usize {
        self.son.len() / 2
    }
    fn fin(&self) -> i64 {
        self.heure + duree(self.trames())
    }
    /// Les deux côtés mélangés, `n` échantillons qui finissent `recul` avant la fin.
    fn mono(&self, n: usize, recul: usize) -> Option<Vec<f32>> {
        let fin = self.passe.len().checked_sub(recul * 2)?;
        Some(self.passe[fin.checked_sub(n * 2)?..fin].as_chunks::<2>().0.iter().map(|t| t[0] + t[1]).collect())
    }
    /// Range un morceau à sa place. `son` vide = silence.
    fn ajoute(&mut self, son: &[f32], n: usize, heure: Option<u64>) {
        let fin = self.fin();
        let heure = heure.map_or(fin, |h| h.min(1 << 60) as i64 + self.decalage);
        let ecart = heure - fin;
        self.delai = (maintenant() - heure).clamp((self.delai - 5_000).max(0), 1_000_000);
        let mut saute = 0;
        if ecart.abs() > duree(PAUSE) {
            // le premier morceau, ou le retour après une pause
            self.son.clear();
            (self.heure, self.trou, self.vrai) = (heure, PAUSE, 0);
        } else if ecart.abs() > 10_000 {
            // un trou, ou du son arrivé trop tard (on l'a déjà inventé). On se cale sur un début de trame, à 5 ms près :
            // sinon chaque trame attendrait ensuite le morceau d'après
            self.coupe();
            self.bouche(self.trames().next_multiple_of(TRAME) - self.trames());
            let k = (heure - self.fin() + 50_000).div_euclid(100_000);
            if k > 0 {
                self.bouche(k as usize * TRAME);
            } else {
                saute = -k as usize * TRAME;
            }
            self.heure = heure + duree(saute) - duree(self.trames());
        } else {
            self.heure += ecart; // l'horloge du son dérive un peu
        }
        for i in saute..n {
            let v = [0, 1].map(|c| son.get(i * 2 + c).map_or(0., |v| if v.is_finite() { v.clamp(-4., 4.) } else { 0. }));
            // des zéros juste après une coupure, c'est encore le trou
            let vide = self.trou > 0 && self.vrai == 0 && v.iter().all(|v| v.abs() < MUET);
            self.pousse((!vide).then_some(v));
        }
    }
    fn bouche(&mut self, n: usize) {
        for _ in 0..n {
            self.pousse(None);
        }
    }
    /// Rien n'est arrivé à temps : on continue sans attendre.
    fn patiente(&mut self, maintenant: i64) {
        if self.trames() < TRAME && self.trou < PAUSE && maintenant - self.heure > self.delai.max(100_000) + 100_000 {
            self.bouche(TRAME - self.trames());
        }
    }
    /// Une trame d'échantillons de plus : du vrai son, ou rien, donc on invente.
    fn pousse(&mut self, v: Option<[f32; 2]>) {
        if v.is_none() && self.trou == 0 {
            self.coupe();
        }
        let s = match v {
            Some(v) if self.trou == 0 => v,
            _ => {
                self.vrai = if v.is_some() { self.vrai + 1 } else { 0 };
                let (b, k) = (self.suite(), self.vrai as f32 / FONDU as f32);
                if self.vrai == FONDU {
                    self.trou = 0;
                }
                v.map_or(b, |v| [0, 1].map(|c| b[c] * (1. - k) + v[c] * k))
            }
        };
        self.son.extend(s);
        self.passe.extend(s);
        if self.passe.len() > PASSE * 8 {
            self.passe.drain(..PASSE * 6);
        }
    }
    /// Le son est coupé ici. Cherche de combien revenir en arrière (5 à 40 ms) pour que la suite s'enchaîne au mieux.
    fn coupe(&mut self) {
        self.vrai = 0;
        if self.trou > 0 {
            return; // déjà coupé
        }
        self.trou = 1;
        if let (Some(fin), Some(m)) = (self.mono(TRAME, 0), self.mono(TRAME * 4 + TRAME / 2, TRAME / 2)) {
            let recul = m.len() - TRAME + TRAME / 2 - cherche(&fin, &m, 0).1;
            self.boucle = self.passe[self.passe.len() - recul * 2..].to_vec();
        }
    }
    /// La suite inventée : le dernier bout en boucle, qui s'éteint en 100 ms.
    fn suite(&mut self) -> [f32; 2] {
        let (n, i) = (self.boucle.len() / 2, self.trou - 1);
        self.trou += 1;
        let force = (1.1 - i as f32 / 4_400.).min(1.);
        if n == 0 || force <= 0. {
            return [0.; 2];
        }
        // à la jointure on repart en miroir pendant 2 ms : jamais de saut, donc pas de clac
        let (j, k) = (i % n, ((i % n) as f32 / 96.).min(1.));
        [0, 1].map(|c| force * (self.boucle[j * 2 + c] * k + self.boucle[(n - 1 - j) * 2 + c] * (1. - k)))
    }
    fn prend(&mut self) -> Option<Trame> {
        if self.trames() < TRAME {
            return None;
        }
        let mut t = Trame { heure: self.heure, son: [0.; TRAME * 2] };
        for (v, s) in t.son.iter_mut().zip(self.son.drain(..TRAME * 2)) {
            *v = s;
        }
        self.heure += duree(TRAME);
        Some(t)
    }
    /// Jette ce qui vient avant `heure`. Rend `false` si tout commence après.
    fn avance(&mut self, heure: i64) -> bool {
        if heure < self.heure - 105 {
            return false; // plus d'un demi-échantillon
        }
        let n = trames(heure - self.heure).min(self.trames());
        self.son.drain(..n * 2);
        self.heure += duree(n);
        true
    }
    /// D'une capture à l'autre, les heures de Windows sont à quelques ms près. On compare les sons pour se caler pile.
    fn cale(&mut self, avant: &File) {
        let fin = self.fin().min(avant.fin());
        let recul = |f: &File| trames(f.fin() - fin);
        // 20 ms d'avant, à retrouver dans 60 ms d'ici
        if let (Some(a), Some(m)) = (avant.mono(TRAME * 2, recul(avant) + TRAME * 2), self.mono(TRAME * 6, recul(self))) {
            let (note, i) = cherche(&a, &m, TRAME * 2);
            if note > 0.5 {
                let d = duree(TRAME * 2) - duree(i);
                self.heure += d;
                self.decalage += d;
            }
        }
    }
    fn remplis(&mut self, c: &Capteur) -> Result<()> {
        c.lis(|m| self.ajoute(m.son, m.trames, m.heure))
    }
}

/// La capture qu'on écoute, et celle qui va la remplacer (le vocal exclu a changé).
#[derive(Default)]
pub struct Voies {
    capteur: Option<Capteur>,
    file: File,
    suivante: Option<(Capteur, File, Instant)>,
}
impl Voies {
    pub fn signaux(&self) -> impl Iterator<Item = HANDLE> + '_ {
        self.capteur.iter().chain(self.suivante.iter().map(|s| &s.0)).map(|c| c.pret.0)
    }
    pub fn ajoute(&mut self, c: Capteur) {
        if self.capteur.is_none() {
            self.capteur = Some(c); // la ligne de temps d'avant continue
        } else {
            self.suivante = Some((c, File::default(), Instant::now()));
        }
    }
    /// Une erreur veut dire qu'une capture est morte : il en faut une autre.
    pub fn remplis(&mut self) -> Result<()> {
        let mut r = Ok(());
        if let Some((c, f, _)) = &mut self.suivante {
            r = f.remplis(c);
            if r.is_err() {
                self.suivante = None;
            }
        }
        if let Some(c) = &self.capteur && let Err(e) = self.file.remplis(c) {
            self.capteur = self.suivante.take().map(|s| s.0);
            r = Err(e);
        }
        r
    }
    pub fn prochaine(&mut self) -> Option<Trame> {
        self.file.patiente(maintenant());
        if let Some((_, f, depuis)) = &mut self.suivante && depuis.elapsed() > CHAUFFE {
            if f.heure > 0 && f.decalage == 0 {
                f.cale(&self.file);
            }
            let ensemble = f.heure > 0 && self.file.trames() >= TRAME && f.avance(self.file.heure);
            if ensemble && let Some(n) = f.prend() {
                let mut t = self.file.prend()?;
                // les deux ont la même chose, à la même heure : on glisse de l'une à l'autre
                for (i, (a, b)) in t.son.iter_mut().zip(&n.son).enumerate() {
                    let k = (i / 2) as f32 / TRAME as f32;
                    *a = *a * (1. - k) + b * k;
                }
                (self.capteur, self.file) = self.suivante.take().map(|s| (Some(s.0), s.1))?;
                return Some(t);
            }
            if ensemble && self.file.trames() < TRAME * 4 {
                return None; // la nouvelle reçoit ses morceaux un peu après l'ancienne : au plus 10 ms à attendre
            }
            if ensemble || depuis.elapsed() > CHAUFFE * 4 {
                // l'une des deux ne donne rien (silence total). Garder l'ancienne ferait entendre le vocal
                self.capteur = self.suivante.take().map(|s| s.0);
            }
        }
        self.file.prend()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un petit accord avec un peu de souffle, différent à gauche et à droite.
    fn musique(i: usize) -> [f32; 2] {
        let t = i as f64 / 48e3;
        let s = |f: f64| (f * t * std::f64::consts::TAU).sin();
        let bruit = ((i.wrapping_mul(2_654_435_761) >> 7) & 0xFFFF) as f64 / 65_536. - 0.5;
        [(0.2 * s(220.) + 0.1 * s(277.2) + 0.1 * s(1318.5) + 0.02 * bruit) as f32, (0.2 * s(220.) + 0.1 * s(329.6) + 0.02 * bruit) as f32]
    }
    fn bout(de: usize, n: usize) -> Vec<f32> {
        (de..de + n).flat_map(musique).collect()
    }
    fn heure(t0: i64, i: usize) -> Option<u64> {
        Some((t0 + duree(i)) as u64)
    }
    fn force(s: &[f32]) -> f64 {
        10. * (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len() as f64 + 1e-20).log10()
    }

    #[test]
    fn decoupe() {
        let (mut f, t0) = (File::default(), maintenant());
        let (mut i, mut l) = (0, Vec::new());
        for n in [441, 480, 7, 1000, 480, 32, 480, 480] {
            f.ajoute(&bout(i, n), n, heure(t0, i));
            i += n;
            while let Some(t) = f.prend() {
                l.push(t);
            }
        }
        assert_eq!(l.len(), i / TRAME);
        for (k, t) in l.iter().enumerate().skip(1) {
            assert!((t.heure - t0 - duree(k * TRAME)).abs() < 10);
            assert_eq!(t.son[..], bout(k * TRAME, TRAME)[..]);
        }
        // valeurs folles, morceau vide, heures absurdes : pas de panique
        for h in [None, Some(0), Some(u64::MAX), Some(1 << 63), heure(t0, i)] {
            f.ajoute(&[f32::NAN, f32::INFINITY, 1e30, -1e30].repeat(240), 480, h);
            f.ajoute(&[], 480, None);
            f.ajoute(&[], 0, h);
            f.patiente(maintenant());
            while let Some(t) = f.prend() {
                assert!(t.crete() <= 4.);
            }
        }
    }

    /// Le cas vu sur Windows 11 : 5 à 60 ms sautées, puis 31 ms de zéros, puis le son.
    #[test]
    fn bouche_les_trous() {
        for manque in [0.003, 0.005, 0.017, 0.054] {
            let (mut f, t0) = (File::default(), maintenant() - 10_000_000);
            let (coupe, manque) = (9_600, (manque * 48e3) as usize);
            let zeros = 1_488;
            f.ajoute(&bout(0, coupe), coupe, heure(t0, 0));
            f.ajoute(&[], zeros, heure(t0, coupe + manque));
            f.ajoute(&bout(coupe + manque + zeros, 9_600), 9_600, heure(t0, coupe + manque + zeros));
            let s: Vec<f32> = f.son.iter().copied().collect();
            let retour = s.len() / 2 - 9_600 - zeros; // le vrai son reprend sur un début de trame, à 5 ms près
            assert!(retour.is_multiple_of(TRAME) && retour.abs_diff(coupe + manque) <= TRAME / 2);
            assert!((f.heure + duree(retour) - t0 - duree(coupe + manque)).abs() < 5);
            let fin = retour + zeros + FONDU;
            assert_eq!(s[fin * 2..], bout(coupe + manque + zeros + FONDU, 9_600 - FONDU)[..]);
            // pas de creux avant 30 ms, et ça ne tombe jamais à rien ; pas de clac : aucune marche plus haute que dans le vrai son
            let normal = force(&s[4_800..coupe * 2]);
            let creux: Vec<f64> = s[coupe * 2..fin * 2].as_chunks::<960>().0.iter().map(|b| (force(b) - normal).round()).collect();
            let marche = |s: &[f32]| s.windows(3).fold(0f32, |m, w| m.max((w[2] - w[0]).abs()));
            println!("trou de {} ms : {creux:?} dB, marche {:.3} pour {:.3}", (retour + zeros - coupe) / 48, marche(&s[coupe * 2 - 4..fin * 2]), marche(&bout(0, coupe)));
            assert!(creux.iter().take(3).all(|c| *c > -4.) && creux.iter().all(|c| *c > -15.));
            assert!(marche(&s[coupe * 2 - 4..fin * 2]) < 1.5 * marche(&bout(0, coupe)));
        }
    }

    /// Windows ne donne plus rien : on continue à l'heure, puis on se tait, puis on reprend.
    #[test]
    fn plus_rien() {
        let (mut f, t0) = (File::default(), maintenant());
        f.ajoute(&bout(0, 480), 480, heure(t0, 0));
        assert!(f.prend().is_some());
        let mut l = vec![];
        for ms in (10..300).step_by(2) {
            let maintenant = t0 + ms * 10_000;
            f.patiente(maintenant);
            while let Some(t) = f.prend() {
                l.push(((maintenant - t.heure) / 10_000, t.crete()));
            }
        }
        assert_eq!(l.len(), PAUSE / TRAME);
        assert!(l.iter().all(|x| (20..=24).contains(&x.0)), "{l:?}");
        assert!(l[0].1 > 0.1 && l[11].1 == 0.);
        // un morceau en retard est jeté pour la partie déjà inventée
        f.ajoute(&bout(9_600, 960), 960, Some((f.heure - duree(480)) as u64));
        assert_eq!(f.trames(), 480);
        // et après une vraie pause, on repart à la bonne heure
        let h = f.heure + 50_000_000;
        f.ajoute(&bout(0, 960), 960, Some(h as u64));
        assert_eq!((f.heure, f.trames()), (h, 960));
    }

    /// Deux captures du même son, dont les heures ne sont pas d'accord ; la nouvelle a un vocal en moins.
    #[test]
    fn cale_deux_captures() {
        // avec plus de souffle : un accord tout seul se ressemble déjà tous les 18 ms, et là, se tromper ne s'entend pas
        let souffle = |i: usize| {
            let x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            ((x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 48) as f32 / 655_360. - 0.05
        };
        let bout = |i: usize, n: usize| -> Vec<f32> { bout(i, n).iter().enumerate().map(|(k, v)| v + souffle(i + k / 2)).collect() };
        for (ecart, bout_de_plus) in [(3.3, 0), (-4.7, 200), (9.1, 480), (0., 77), (-17.5, 480), (19., 300)] {
            let (mut a, mut b, t0) = (File::default(), File::default(), maintenant());
            let ecart = (ecart * 1e4) as i64;
            for i in (0..9_600).step_by(480) {
                let avec: Vec<f32> = bout(i, 480).iter().enumerate().map(|(k, v)| v + 0.1 * ((i * 2 + k) as f32 * 0.031).sin()).collect();
                a.ajoute(&avec, 480, heure(t0, i));
                b.ajoute(&bout(i, 480), 480, heure(t0 + ecart, i));
            }
            b.ajoute(&bout(9_600, bout_de_plus), bout_de_plus, heure(t0 + ecart, 9_600));
            b.cale(&a);
            assert!((b.heure - t0).abs() <= 2 * 208, "{} ms", (b.heure - t0) as f64 / 1e4);
            b.ajoute(&bout(9_600 + bout_de_plus, 480), 480, heure(t0 + ecart, 9_600 + bout_de_plus));
            assert_eq!((b.trames(), b.trou), (9_600 + bout_de_plus + 480, 0)); // la suite s'enchaîne toujours
        }
        // du silence : on ne touche à rien
        let (mut a, mut b, t0) = (File::default(), File::default(), maintenant());
        a.ajoute(&[], 9_600, heure(t0, 0));
        b.ajoute(&[], 9_600, heure(t0 + 30_000, 0));
        b.cale(&a);
        assert_eq!(b.decalage, 0);
    }

    #[test]
    fn avance_cale_a_l_echantillon() {
        let (mut f, t0) = (File::default(), maintenant());
        f.ajoute(&bout(0, 960), 960, heure(t0, 0));
        assert!(!f.avance(t0 - 10_000)); // commence après
        assert!(f.avance(t0 + 34_567));
        assert!((f.heure - t0 - 34_567).abs() <= 105); // un demi-échantillon
        let i = ((f.heure - t0) as f64 * 48e3 / 1e7).round() as usize;
        assert_eq!(f.prend().unwrap().son[(FONDU - i) * 2..], bout(i, TRAME)[(FONDU - i) * 2..]);
    }
}
