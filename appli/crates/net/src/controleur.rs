//! Le contrôle de congestion, fait pour une vidéo en direct.
//!
//! Ceux de la bibliothèque sont pensés pour télécharger : Cubic s'effondre dès que 0,5 % des paquets se perdent
//! (n'importe quel wifi), et BBR3 cale son débit sur ce que l'encodeur produit déjà, donc une grosse image
//! met longtemps à passer (mesures dans `examples/banc`). Ici :
//!
//! - on mesure le débit livré comme BBR, et on envoie chaque image 2,5 fois plus vite que ça ;
//! - jamais plus de 40 ms de file d'attente chez l'opérateur ou dans la box : le reste attend ici, où on peut
//!   encore choisir de le jeter ;
//! - une perte isolée ne veut rien dire ; c'est le retard qui s'installe, ou plus de 12 % de pertes, qui dit
//!   que la ligne est pleine. On se cale alors tout de suite sur le débit livré à l'instant.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iroh::endpoint::{Controller, ControllerFactory, ControllerMetrics, RttEstimator};

const FILE: f64 = 0.040;
const ELAN: f64 = 2.5;
const ELAN_PLEIN: f64 = 1.25;
/// Débit supposé (octets/s) : au tout début, puis une fois qu'on a vu la ligne pleine, et juste après.
const DEPART: f64 = 20e6 / 8.;
const PRUDENT: f64 = 8e6 / 8.;
const PLANCHER: f64 = 1.5e6 / 8.;
const PERTES_MAX: f64 = 0.12;

#[derive(Debug)]
pub struct TempsReel;

#[derive(Clone, Debug)]
struct Etat {
    livre: u64,
    livre_a: Instant,
    en_vol: u64,
    /// (heure d'envoi, ce qui était livré à ce moment-là, et depuis quand)
    partis: VecDeque<(Instant, u64, Instant)>,
    /// Des -rtt, donc le plus petit trajet des dernières secondes, et celui de l'instant. (La moyenne de la bibliothèque
    /// commence à 333 ms avant la première mesure : elle ferait croire que la ligne est pleine dès le départ.)
    trajet: Record,
    trajet_recent: Record,
    debit: Record,
    debit_recent: Record,
    /// Reçus et perdus depuis le début de la mesure en cours.
    bilan: (Instant, u64, u64),
    plein: Option<Instant>,
    suppose: f64,
    fenetre: u64,
    cadence: f64,
}

/// Plus grande valeur vue pendant la période en cours et la précédente.
#[derive(Clone, Debug)]
struct Record {
    periode: Duration,
    debut: Instant,
    avant: f64,
    ici: f64,
}

impl Record {
    fn new(periode_ms: u64, t: Instant) -> Self {
        Record { periode: Duration::from_millis(periode_ms), debut: t, avant: f64::MIN, ici: f64::MIN }
    }

    fn note(&mut self, t: Instant, v: f64) {
        if t - self.debut > self.periode {
            (self.debut, self.avant, self.ici) = (t, self.ici, f64::MIN);
        }
        self.ici = self.ici.max(v);
    }

    fn max(&self) -> f64 {
        self.avant.max(self.ici)
    }
}

impl ControllerFactory for TempsReel {
    fn build(self: Arc<Self>, t: Instant, _: u16) -> Box<dyn Controller> {
        Box::new(Etat {
            livre: 0,
            livre_a: t,
            en_vol: 0,
            partis: VecDeque::new(),
            trajet: Record::new(2500, t),
            trajet_recent: Record::new(50, t),
            debit: Record::new(1500, t),
            debit_recent: Record::new(200, t),
            bilan: (t, 0, 0),
            plein: None,
            suppose: DEPART,
            fenetre: 64 << 10,
            cadence: DEPART * ELAN,
        })
    }
}

impl Etat {
    fn regle(&mut self, t: Instant) {
        let (debut, recus, perdus) = self.bilan;
        if t - debut > Duration::from_millis(250) {
            if perdus > 20_000 && perdus as f64 > PERTES_MAX * (recus + perdus) as f64 {
                self.plein = Some(t);
            }
            self.bilan = (t, 0, 0);
        }
        let trajet = (-self.trajet.max()).clamp(0., 2.);
        if -self.trajet_recent.max() > trajet + FILE {
            self.plein = Some(t);
        }
        let depuis = self.plein.map_or(Duration::MAX, |p| t - p);
        if self.plein.is_some() {
            self.suppose = PRUDENT;
        }
        let plancher = if depuis < Duration::from_secs(10) { PLANCHER } else { self.suppose };
        let (debit, elan) = if depuis < Duration::from_millis(500) {
            (self.debit_recent.max(), ELAN_PLEIN)
        } else {
            (self.debit.max(), ELAN)
        };
        let debit = debit.max(plancher);
        self.cadence = debit * elan;
        self.fenetre = ((debit * (trajet + FILE)) as u64).max(16 << 10);
    }
}

impl Controller for Etat {
    fn on_packet_sent(&mut self, t: Instant, octets: u16, _: u64) {
        if self.en_vol == 0 {
            self.livre_a = t; // le temps passé à ne rien envoyer ne compte pas
        }
        self.en_vol += octets as u64;
        if self.partis.back().is_none_or(|p| p.0 < t) {
            self.partis.push_back((t, self.livre, self.livre_a));
        }
    }

    fn on_ack(&mut self, t: Instant, envoi: Instant, octets: u64, _: u64, _: bool, _: &RttEstimator) {
        self.livre += octets;
        self.livre_a = t;
        self.bilan.1 += octets;
        if let Ok(i) = self.partis.binary_search_by_key(&envoi, |p| p.0) {
            let (_, livre, depuis) = self.partis[i];
            let duree = (t - depuis).as_secs_f64();
            if duree > 1e-4 {
                let debit = (self.livre - livre) as f64 / duree;
                self.debit.note(t, debit);
                self.debit_recent.note(t, debit);
            }
        }
        let rtt = -(t - envoi).as_secs_f64();
        self.trajet.note(t, rtt);
        self.trajet_recent.note(t, rtt);
        self.regle(t);
    }

    fn on_end_acks(&mut self, t: Instant, en_vol: u64, _: bool, _: Option<u64>) {
        self.en_vol = en_vol;
        while self.partis.front().is_some_and(|p| t - p.0 > Duration::from_secs(3)) {
            self.partis.pop_front();
        }
    }

    fn on_packet_lost(&mut self, octets: u16, _: u64, _: Instant) {
        self.bilan.2 += octets as u64;
    }

    fn on_congestion_event(&mut self, t: Instant, _: Instant, panne: bool, _: bool, _: u64, _: u64) {
        if panne {
            self.plein = Some(t);
        }
    }

    fn on_mtu_update(&mut self, _: u16) {}

    fn window(&self) -> u64 {
        self.fenetre
    }

    fn metrics(&self) -> ControllerMetrics {
        let mut m = ControllerMetrics::default();
        m.congestion_window = self.fenetre;
        m.pacing_rate = Some(self.cadence as u64);
        m.bandwidth_estimate = Some((self.debit.max().max(0.) * 8.) as u64);
        m
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        64 << 10
    }

    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}
