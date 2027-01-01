//! La vidéo : un flux QUIC par image, envoyés dans l'ordre (jamais entrelacés).
//!
//! Côté hôte (`File`), une par invité : on sait qu'une image est arrivée quand tout son flux est confirmé.
//! Si la plus vieille image en route a plus de 150 ms de retard, on jette les suivantes, on laisse la file se
//! vider, on demande une image clé et on repart dessus. L'encodeur, lui, n'attend jamais.
//!
//! Côté invité (`Remise`) : on remet dans l'ordre, et une image n'est livrée que si celle d'avant l'a été.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use bytes::Bytes;
use iroh::endpoint::{Connection, SendStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::{Entete, PERIMEE, ms, secours, transport, verrou};

/// Plus un trajet : renvoyer un paquet perdu prend un aller-retour, et ça ne veut pas dire que la file est pleine.
const RETARD_MAX: Duration = Duration::from_millis(150);
/// À la reprise, une image qui a plus de retard que ça ne vaut plus le coup d'être envoyée.
const RETARD_REPRISE: Duration = Duration::from_millis(30);
/// Pendant l'attente, au-delà on annule tout au lieu de laisser la file se vider.
const RETARD_PERDU: Duration = Duration::from_millis(400);
/// Une image clé est grosse : on lui laisse plus de temps.
const CLE_PERDUE: Duration = Duration::from_secs(3);
const EN_VOL_MAX: usize = 60;
const OCTETS_MAX: usize = 12 << 20;
/// L'encodeur ne répond pas toujours à la première demande.
const REDEMANDE: Duration = Duration::from_millis(500);
const SECONDE: Duration = Duration::from_secs(1);
/// Retard moyen (plus un trajet) à partir duquel on dit que la connexion ne suit pas.
const RETARD_LOURD_MS: f32 = 60.;

pub struct File {
    etat: Mutex<Etat>,
    vers: mpsc::UnboundedSender<Envoi>, // bornée par EN_VOL_MAX
    /// Part de paquets perdus à prévoir dans le secours de chaque image (un f32). 0 : pas de secours.
    secours: AtomicU32,
}

pub struct Envoi {
    /// 0 : pas une image, mais un paquet de son trop gros pour un datagramme.
    num: u64,
    data: Bytes,
    annule: oneshot::Receiver<()>,
    _garde: Option<oneshot::Sender<()>>,
}

struct EnVol {
    num: u64,
    image: Entete,
    octets: usize,
    depuis: Instant,
    /// Le lâcher annule l'envoi.
    _annule: oneshot::Sender<()>,
}

#[derive(Default)]
struct Etat {
    num: u64,
    vol: VecDeque<EnVol>,
    octets: usize,
    sons: usize,
    /// (flux, seq) de la dernière image acceptée.
    derniere: Option<(u32, u32)>,
    /// On jette tout jusqu'à la prochaine image clé.
    attente: bool,
    demande: Option<Instant>,
    trajet: Plancher,
    retard_ms: f32,
    livre: Debit,
    souci: Option<Instant>,
}

impl File {
    pub fn new() -> (Arc<File>, mpsc::UnboundedReceiver<Envoi>) {
        let (vers, file) = mpsc::unbounded_channel();
        (Arc::new(File { etat: Mutex::new(Etat { attente: true, ..Default::default() }), vers, secours: 0.into() }), file)
    }

    /// Une image de plus. Jamais bloquant. Rend `true` s'il faut demander une image clé à l'encodeur.
    pub fn pousse(&self, data: Bytes) -> bool {
        let Some(image) = Entete::lit(&data) else { return false };
        let (mut e, t) = (verrou(&self.etat), Instant::now());
        let retard = e.retard(t);
        if image.cle {
            let autre_flux = e.derniere.is_some_and(|(f, _)| f != image.flux);
            if e.attente && !autre_flux && retard > RETARD_REPRISE && e.vol.iter().any(|v| v.image.cle) {
                return false; // il y en a déjà une qui peine à passer : une de plus n'arrangerait rien
            }
            if (e.attente || autre_flux) && retard > RETARD_REPRISE {
                e.annule_tout();
            }
        } else if e.attente || !image.suit(e.derniere) {
            e.attente = true;
            e.menage(t);
            return e.demande_cle(t);
        } else if retard > RETARD_MAX + e.trajet.0 || e.vol.len() >= EN_VOL_MAX || e.octets > OCTETS_MAX {
            e.attente = true;
            e.souci = Some(t);
            return e.demande_cle(t);
        }
        e.attente = false;
        e.demande = None;
        e.derniere = Some((image.flux, image.seq));
        e.num += 1;
        let (num, octets, (lache, annule)) = (e.num, data.len(), oneshot::channel());
        e.octets += octets;
        e.vol.push_back(EnVol { num, image, octets, depuis: t, _annule: lache });
        let _ = self.vers.send(Envoi { num, data, annule, _garde: None }); // fermé : l'invité vient de partir
        false
    }

    pub fn pousse_son(&self, data: Bytes) {
        let mut e = verrou(&self.etat);
        if e.sons < 10 {
            e.sons += 1;
            let (garde, annule) = oneshot::channel();
            let _ = self.vers.send(Envoi { num: 0, data, annule, _garde: Some(garde) });
        }
    }

    fn arrivee(&self, num: u64, ok: bool) -> bool {
        let (mut e, t) = (verrou(&self.etat), Instant::now());
        if num == 0 {
            e.sons = e.sons.saturating_sub(1);
        }
        if let Some(i) = e.vol.iter().position(|v| v.num == num)
            && let Some(v) = e.vol.remove(i)
        {
            e.octets -= v.octets;
            if ok {
                let retard = ms((t - v.depuis).saturating_sub(e.trajet.0));
                e.retard_ms += (retard - e.retard_ms) * 0.15;
                e.livre.ajoute(t, v.octets);
                if e.retard_ms > RETARD_LOURD_MS + ms(e.trajet.0) {
                    e.souci = Some(t);
                }
            }
        }
        e.demande_cle(t)
    }

    /// (débit livré en Mb/s, retard en ms, saturé ?)
    pub fn mesures(&self) -> (f32, f32, bool) {
        let (e, t) = (verrou(&self.etat), Instant::now());
        (e.livre.mbps(t), e.retard_ms.max(ms(e.retard(t))), e.souci.is_some_and(|s| t - s < 2 * SECONDE))
    }
}

impl Etat {
    /// Temps d'attente de la plus vieille image en route, trajet normal déduit.
    fn retard(&self, t: Instant) -> Duration {
        self.vol.front().map_or(Duration::ZERO, |v| (t - v.depuis).saturating_sub(self.trajet.0))
    }

    fn annule_tout(&mut self) {
        self.vol.clear();
        self.octets = 0;
    }

    /// Ce qui traîne encore dans la file sert-il à quelque chose ?
    fn menage(&mut self, t: Instant) {
        let max = if self.vol.front().is_some_and(|v| v.image.cle) { CLE_PERDUE } else { RETARD_PERDU };
        if self.retard(t) > max {
            self.annule_tout();
            self.souci = Some(t);
        }
    }

    /// Demande une image clé dès que la file est vidée, c'est-à-dire quand il ne reste que ce qui est en
    /// train de voyager (débit x trajet).
    fn demande_cle(&mut self, t: Instant) -> bool {
        let en_voyage = self.livre.octets_par_s(t) * self.trajet.0.as_secs_f32();
        let vide = self.vol.is_empty() || (self.octets as f32) < en_voyage;
        let ok = self.attente && vide && self.demande.is_none_or(|d| t - d >= REDEMANDE);
        if ok {
            self.demande = Some(t);
        }
        ok
    }
}

/// Envoie les images d'un invité jusqu'à ce que la connexion se ferme.
/// `repare` : l'invité sait refaire une image avec son secours.
pub async fn envoie(conn: &Connection, file: &File, repare: bool, mut images: mpsc::UnboundedReceiver<Envoi>, cle: impl Fn()) -> Result<()> {
    let mut pertes = Pertes::default();
    let mut vol = JoinSet::new();
    let mut tic = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            Some(mut i) = images.recv() => {
                let s = tokio::select! {
                    biased;
                    _ = &mut i.annule => continue,
                    s = conn.open_uni() => s?,
                };
                s.set_incremental(false)?;
                s.set_priority((i.num == 0) as i32)?; // le son passe devant
                let prevu = if i.num == 0 { 0. } else { f32::from_bits(file.secours.load(Relaxed)) };
                vol.spawn(une_image(s, i, prevu));
            }
            Some(Ok((num, ok))) = vol.join_next() => if file.arrivee(num, ok) { cle() },
            _ = tic.tick() => {
                let (rtt_ms, _) = transport::route(conn); // à part : peut attendre, et pousse() ne doit jamais attendre
                let mut e = verrou(&file.etat);
                e.trajet.mesure(rtt_ms);
                if repare {
                    let s = conn.stats();
                    let prevu = pertes.note(s.udp_tx.datagrams, s.lost_packets);
                    // tout près, le renvoi va aussi vite ; et une ligne pleine n'a pas besoin qu'on en rajoute
                    let utile = pertes.vue.is_some_and(|t| t.elapsed() < 60 * SECONDE) && ms(e.trajet.0) > PRES_MS && e.souci.is_none_or(|t| t.elapsed() > 5 * SECONDE) && prevu < 0.12;
                    file.secours.store(if utile { prevu.max(SECOURS_MIN) } else { 0. }.to_bits(), Relaxed);
                }
            }
        }
    }
}

async fn une_image(mut s: SendStream, mut i: Envoi, prevu: f32) -> (u64, bool) {
    let ok = tokio::select! {
        biased;
        _ = &mut i.annule => None,
        ok = async {
            let data = if prevu > 0. { secours::protege(&i.data, prevu as f64).unwrap_or(i.data) } else { i.data };
            // l'invité peut avoir déjà refait l'image et dire stop avant qu'on ait fini
            if s.write_chunk(data).await.is_ok() { let _ = s.finish(); }
            match s.stopped().await {
                Ok(Some(c)) if c == secours::DEJA.into() => {
                    let _ = s.reset(secours::DEJA.into()); // plus rien à renvoyer
                    Some(true)
                }
                fin => Some(matches!(fin, Ok(None))),
            }
        } => ok,
    };
    if ok.is_none() {
        let _ = s.reset(PERIMEE.into());
    }
    (i.num, ok == Some(true))
}

/// Après une perte, toujours de quoi réparer la suivante (Sunshine met 20 % en permanence ; ici, environ 5, et rien sur une ligne propre).
const SECOURS_MIN: f32 = 0.001;
const PRES_MS: f32 = 6.;

/// La part de paquets perdus : monte vite, redescend en une dizaine de secondes.
#[derive(Default)]
struct Pertes {
    avant: (u64, u64),
    part: f32,
    vue: Option<Instant>,
}

impl Pertes {
    fn note(&mut self, partis: u64, perdus: u64) -> f32 {
        let (n, p) = (partis.saturating_sub(self.avant.0), perdus.saturating_sub(self.avant.1));
        if n >= 300 {
            let part = p as f32 / n as f32;
            if p > 0 { self.vue = Some(Instant::now()) }
            self.part += (part - self.part) * if part > self.part { 0.5 } else { 0.05 };
            self.avant = (partis, perdus);
        }
        self.part
    }
}

/// Le trajet normal : le plus petit aller-retour des 10 à 20 dernières secondes (sans file d'attente, donc).
#[derive(Default)]
struct Plancher(Duration, Option<(Instant, f32, f32)>);

impl Plancher {
    fn mesure(&mut self, rtt_ms: f32) {
        let t = Instant::now();
        let (debut, avant, ici) = self.1.get_or_insert((t, rtt_ms, rtt_ms));
        *ici = ici.min(rtt_ms);
        if t - *debut > 10 * SECONDE {
            (*debut, *avant, *ici) = (t, *ici, rtt_ms);
        }
        self.0 = Duration::from_secs_f32(avant.min(*ici) / 1000.);
    }
}

/// Octets passés pendant la dernière seconde.
#[derive(Default)]
pub struct Debit(VecDeque<(Instant, usize)>);

impl Debit {
    pub fn ajoute(&mut self, t: Instant, octets: usize) {
        self.0.push_back((t, octets));
        while self.0.front().is_some_and(|(q, _)| t - *q > SECONDE) {
            self.0.pop_front();
        }
    }

    fn octets_par_s(&self, t: Instant) -> f32 {
        self.0.iter().filter(|(q, _)| t - *q < SECONDE).map(|(_, o)| o).sum::<usize>() as f32
    }

    pub fn mbps(&self, t: Instant) -> f32 {
        self.octets_par_s(t) * 8e-6
    }
}

/// Ce qu'a donné un flux, une fois lu en entier.
pub enum Colis {
    Image(Entete, Bytes),
    /// Annulé par l'hôte (il va demander une image clé tout seul) ou illisible.
    Perdu { annule: bool },
    /// Pas une image : ne casse pas la chaîne.
    Autre,
}

#[derive(Default)]
pub struct Remise {
    attendu: u64,
    recus: BTreeMap<u64, Colis>,
    derniere: Option<(u32, u32)>,
    /// Faux tant qu'on attend une image clé.
    chaine: bool,
    /// Depuis quand il faut une image clé, et si c'est à nous de la demander.
    pub manque: Option<(Instant, bool)>,
}

const RECUS_MAX: usize = 300;
const RECUS_OCTETS_MAX: usize = 64 << 20;

impl Remise {
    /// Range un colis (`num` : numéro du flux, donc ordre d'envoi) et rend les images à livrer. Le second
    /// résultat dit jusqu'où tout est réglé : les flux d'avant ne servent plus.
    pub fn range(&mut self, num: u64, c: Colis) -> (Vec<Bytes>, u64) {
        if num < self.attendu {
            return (vec![], self.attendu);
        }
        if matches!(c, Colis::Image(e, _) if e.cle) {
            // une image clé complète n'a besoin de personne : on saute ce qui traîne avant elle
            self.recus = self.recus.split_off(&num);
            self.attendu = num;
        }
        self.recus.insert(num, c);
        let octets: usize = self.recus.values().map(|c| if let Colis::Image(_, d) = c { d.len() } else { 0 }).sum();
        if self.recus.len() > RECUS_MAX || octets > RECUS_OCTETS_MAX {
            self.casse(false); // un hôte normal n'en laisse jamais autant en plan
            self.attendu = self.recus.keys().next().copied().unwrap_or(num);
        }
        let mut sortie = vec![];
        while let Some(c) = self.recus.remove(&self.attendu) {
            self.attendu += 1;
            match c {
                Colis::Image(e, d) if e.cle || (self.chaine && e.suit(self.derniere)) => {
                    self.derniere = Some((e.flux, e.seq));
                    self.chaine = true;
                    self.manque = None;
                    sortie.push(d);
                }
                Colis::Image(..) => self.casse(false),
                Colis::Perdu { annule } => self.casse(annule),
                Colis::Autre => {}
            }
        }
        (sortie, self.attendu)
    }

    /// Il manque une image : plus rien ne sort avant la prochaine image clé.
    pub fn casse(&mut self, annule: bool) {
        self.chaine = false;
        if self.manque.is_none() {
            self.manque = Some((Instant::now(), !annule));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(cle: bool, flux: u32, seq: u32, octets: usize) -> Bytes {
        let mut b = vec![0; 24 + octets];
        (b[0], b[1], b[2]) = (crate::VIDEO, cle as u8, 1);
        b[8..12].copy_from_slice(&seq.to_le_bytes());
        b[12..16].copy_from_slice(&flux.to_le_bytes());
        b.into()
    }

    fn colis(cle: bool, flux: u32, seq: u32) -> Colis {
        let d = image(cle, flux, seq, 10);
        Colis::Image(Entete::lit(&d).unwrap(), d)
    }

    fn sorties(r: &mut Remise, num: u64, c: Colis) -> Vec<(u32, u32)> {
        r.range(num, c).0.iter().map(|d| Entete::lit(d).map(|e| (e.flux, e.seq)).unwrap()).collect()
    }

    #[test]
    fn remise_en_ordre() {
        let mut r = Remise::default();
        assert_eq!(sorties(&mut r, 1, colis(false, 1, 1)), []);
        assert_eq!(sorties(&mut r, 0, colis(true, 1, 0)), [(1, 0), (1, 1)]);
        assert_eq!(sorties(&mut r, 4, colis(false, 1, 3)), []);
        assert_eq!(sorties(&mut r, 3, Colis::Autre), []);
        assert_eq!(sorties(&mut r, 2, colis(false, 1, 2)), [(1, 2), (1, 3)]);
        // une image annulée : plus rien avant la clé, et ce n'est pas à nous de la demander tout de suite
        assert_eq!(sorties(&mut r, 5, Colis::Perdu { annule: true }), []);
        assert!(matches!(r.manque, Some((_, false))));
        assert_eq!(sorties(&mut r, 6, colis(false, 1, 5)), []);
        assert_eq!(sorties(&mut r, 7, colis(true, 1, 9)), [(1, 9)]);
        assert!(r.manque.is_none());
        // un trou dans les numéros : l'hôte a sauté une image sans le dire
        assert_eq!(sorties(&mut r, 8, colis(false, 1, 11)), []);
        assert!(matches!(r.manque, Some((_, true))));
        // nouveau flux : sa clé passe devant ce qui traîne, et les retardataires sont ignorés
        assert_eq!(sorties(&mut r, 12, colis(false, 2, 1)), []);
        assert_eq!(sorties(&mut r, 11, colis(true, 2, 0)), [(2, 0), (2, 1)]);
        assert_eq!(sorties(&mut r, 9, colis(false, 1, 12)), []);
        assert_eq!(sorties(&mut r, 13, colis(false, 1, 13)), [], "une image de l'ancien flux ne suit pas");
    }

    #[test]
    fn remise_bornee() {
        let mut r = Remise::default();
        for n in 1..10_000 {
            r.range(n, colis(false, 1, n as u32)); // le flux 0 n'arrive jamais
            assert!(r.recus.len() <= RECUS_MAX);
        }
    }

    #[test]
    fn file_de_lhote() {
        let (f, mut envois) = File::new();
        assert!(f.pousse(image(false, 1, 0, 9)), "sans image clé au début, on la demande");
        assert!(!f.pousse(image(false, 1, 1, 9)), "mais pas à chaque image");
        assert!(!f.pousse(image(true, 1, 2, 9)) && !f.pousse(image(false, 1, 3, 9)));
        assert!(!f.pousse(Bytes::from_static(b"n'importe quoi")));
        assert_eq!((envois.try_recv().unwrap().num, envois.try_recv().unwrap().num), (1, 2));
        assert!(!f.pousse(image(false, 1, 5, 9)), "trou : on jette, la clé attendra que la file soit vide");
        assert!(envois.try_recv().is_err());
        f.arrivee(1, true);
        assert!(f.arrivee(2, true), "file vide : on demande la clé");
        assert!(!f.pousse(image(true, 1, 6, 9)));
        // 60 images sans confirmation : on s'arrête là
        for s in 7..200 {
            f.pousse(image(false, 1, s, 9));
        }
        let mut n: Vec<_> = std::iter::from_fn(|| envois.try_recv().ok()).collect();
        assert_eq!(n.len(), EN_VOL_MAX);
        assert!(f.mesures().2, "saturé");
        // la clé d'un nouveau flux remplace ce qui traîne
        std::thread::sleep(Duration::from_millis(40));
        f.pousse(image(true, 2, 0, 9));
        assert!(n.iter_mut().all(|e| matches!(e.annule.try_recv(), Err(oneshot::error::TryRecvError::Closed))));
        assert_eq!(verrou(&f.etat).vol.len(), 1);
        assert_eq!(verrou(&f.etat).octets, 33);
    }
}
