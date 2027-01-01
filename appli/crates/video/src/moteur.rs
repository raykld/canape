//! Le thread de capture : attend le bon moment, prend l'image la plus récente, la donne à chaque voie.
use anyhow::{Context, Result, anyhow};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

use crate::carte::{Carte, Minuterie, maintenant, priorite_programme, priorite_thread};
use crate::ecran::{AutreCarte, Duplication, Prise, trouve};
use crate::encode::Moteur;
use crate::peintre::{Apercu, Peintre, Toile};
use crate::voie::Voie;
use crate::{Cle, Evenement, Reglage, Sortie, Source};

pub enum Ordre {
    Flux(Vec<Reglage>),
    ImageCle(Cle),
    Fps(u32),
    Panne, // pour les tests : fait comme si la carte avait planté
}

const REPOS: u64 = 100_000; // écran immobile : 10 images par seconde
const FINITION: u64 = 400_000; // juste après un mouvement : pleine cadence, le temps que l'image devienne nette
const APERCU: u64 = 110_000;
const AVANCE: i64 = 700; // on vise 0,7 ms après l'affichage par Windows

enum Vivante {
    Ecran(Box<Duplication>),
    Mire { vue: Toile, n: u32 },
}

impl Vivante {
    fn vue(&self) -> &Toile {
        match self {
            Vivante::Ecran(d) => &d.vue,
            Vivante::Mire { vue, .. } => vue,
        }
    }
}

/// Tout ce qui vit sur la carte. Refait en entier si la carte plante ou si l'écran change de carte.
struct Scene {
    voies: Vec<Voie>, // en premier : les encodeurs se ferment avant le reste
    source: Vivante,
    apercu: Apercu,
    peintre: Peintre,
    carte: Carte,
}

impl Scene {
    fn new(source: &Source) -> Result<Self> {
        let (carte, source) = match source {
            Source::Ecran(id) => {
                let s = trouve(id)?.context("Cet écran n'est plus là.")?;
                let c = Carte::new(Some(&s.carte))?;
                let d = Duplication::new(&c, &s)?;
                (c, Vivante::Ecran(d.into()))
            }
            Source::Mire { w, h } => {
                let c = Carte::new(trouve("")?.as_ref().map(|s| &s.carte))?;
                let vue = Toile::new(&c, (*w).clamp(64, 8192), (*h).clamp(64, 8192), DXGI_FORMAT_B8G8R8A8_UNORM)?;
                (c, Vivante::Mire { vue, n: 0 })
            }
        };
        let peintre = Peintre::new(&carte)?;
        let apercu = Apercu::new(&carte, source.vue().w, source.vue().h)?;
        Ok(Self { voies: vec![], source, apercu, peintre, carte })
    }
}

pub struct Pilote {
    pub source: Source,
    pub fps: u32,
    pub moteur: Moteur,
    pub sortie: Sortie,
    pub ordres: Receiver<Ordre>,
    pub reglages: Vec<Reglage>,
    pub panne: bool,
    pub refus: u64, // une voie n'a pas pu s'ouvrir : pas de nouvel essai avant cette heure
}

pub fn borne_fps(fps: u32) -> u32 {
    fps.clamp(10, 120)
}

impl Pilote {
    /// Le thread entier. `pret` reçoit le résultat du premier démarrage.
    pub fn tourne(mut self, pret: Sender<Result<()>>) {
        priorite_programme();
        let _priorite = priorite_thread();
        if matches!(self.source, Source::Ecran(_)) {
            // à la manette, Windows croit que personne n'est là et éteindrait l'écran
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        }
        let mut scene = match Scene::new(&self.source) {
            Ok(s) => s,
            Err(e) => {
                _ = pret.send(Err(e));
                return;
            }
        };
        _ = pret.send(Ok(()));
        let mut echecs = 0;
        loop {
            let debut = maintenant();
            match self.joue(&mut scene) {
                Ok(()) => return,
                Err(e) if scene.carte.perdue() || e.is::<AutreCarte>() => {
                    // driver mis à jour, carte plantée... : on refait tout, sans déranger personne
                    drop(scene);
                    echecs = if maintenant() - debut > 10_000_000 { 0 } else { echecs };
                    scene = loop {
                        if !self.ecoute(&mut []) {
                            return;
                        }
                        match Scene::new(&self.source) {
                            Ok(s) => break s,
                            Err(e) if echecs > 60 => return (self.sortie)(Evenement::Arret(format!("{e:#}"))),
                            Err(_) => echecs += 1,
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    };
                }
                Err(e) => return (self.sortie)(Evenement::Arret(format!("{e:#}"))),
            }
        }
    }

    /// Prend les ordres en attente. Faux : c'est fini.
    fn ecoute(&mut self, voies: &mut [Voie]) -> bool {
        loop {
            match self.ordres.try_recv() {
                Ok(Ordre::Flux(r)) => self.reglages = r,
                Ok(Ordre::Fps(f)) => self.fps = borne_fps(f),
                Ok(Ordre::Panne) => self.panne = true,
                Ok(Ordre::ImageCle(c)) => voies.iter_mut().filter(|v| v.cle == c).for_each(Voie::image_cle),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        true
    }

    /// Ouvre, ferme et règle les voies pour coller à la liste demandée.
    fn accorde(&mut self, s: &mut Scene, taille: &mut (u32, u32)) -> Result<()> {
        let vraie = (s.source.vue().w, s.source.vue().h);
        if *taille != vraie {
            s.voies.clear(); // l'écran a changé de taille : nouveaux flux
            s.apercu = Apercu::new(&s.carte, vraie.0, vraie.1)?;
            *taille = vraie;
        }
        s.voies.retain(|v| self.reglages.iter().any(|r| r.cle == v.cle));
        for i in 0..self.reglages.len() {
            let r = self.reglages[i];
            let debit = r.debit.clamp(200_000, 200_000_000);
            match s.voies.iter().find(|v| v.cle == r.cle) {
                Some(v) => v.regle(debit, self.fps),
                None if maintenant() < self.refus => {}
                None => match Voie::new(&s.carte, r.cle, debit, self.fps, vraie, self.moteur, self.sortie.clone()) {
                    Ok(v) => s.voies.push(v),
                    Err(e) => {
                        eprintln!("{}p {:?} : {e:#}", r.cle.hauteur, r.cle.codec);
                        self.refus = maintenant() + 1_000_000;
                    }
                },
            }
        }
        s.voies.sort_by_key(|v| v.cle.hauteur); // les petites d'abord : elles ne font presque pas attendre les grandes
        Ok(())
    }

    /// La boucle. Ok : on nous a demandé d'arrêter.
    fn joue(&mut self, s: &mut Scene) -> Result<()> {
        let minuterie = Minuterie::new()?;
        let mut taille = (s.source.vue().w, s.source.vue().h);
        let mut creneau = maintenant(); // pas d'image avant cette heure
        let mut retour = 0; // rien de neuf à l'écran : heure du prochain coup d'œil
        let (mut dernier, mut mouvement, mut dernier_apercu, mut dernier_pts) = (0, 0, 0, 0);
        loop {
            if !self.ecoute(&mut s.voies) {
                return Ok(());
            }
            if std::mem::take(&mut self.panne) {
                return Err(AutreCarte.into());
            }
            self.accorde(s, &mut taille)?;
            let periode = 1_000_000 / self.fps as u64;
            minuterie.jusqua(creneau.max(retour));

            let mut t = maintenant();
            let mut pts = None;
            match &mut s.source {
                Vivante::Mire { vue, n } => {
                    s.peintre.mire(vue, *n)?;
                    // si on a pris du retard, l'image suivante est celle qu'on devrait voir à son heure
                    let passes = 1 + t.saturating_sub(creneau) / periode;
                    *n = n.wrapping_add(passes as u32);
                    creneau += passes * periode;
                    pts = Some(t);
                }
                Vivante::Ecran(d) => {
                    // au créneau, l'image la plus récente ; s'il n'y en a pas encore, on revient voir très vite
                    match d.prend(&s.peintre)? {
                        Prise::Neuve(affichee) => {
                            t = maintenant();
                            let affichee = affichee.min(t);
                            // calage doux sur l'écran : si l'image nous attendait depuis longtemps, on passera un poil plus tôt
                            let ecart = ((t - affichee) as i64 - AVANCE).clamp(-4000, 4000) / 20;
                            creneau = (creneau + periode).saturating_add_signed(-ecart).max(t + periode / 2);
                            pts = Some(affichee);
                        }
                        Prise::Rien => retour = t + if t < mouvement + FINITION { 500 } else { 2000 },
                    }
                    if !d.remplie {
                        continue;
                    }
                }
            }
            if s.carte.perdue() {
                return Err(anyhow!("la carte graphique a redémarré"));
            }
            if pts.is_some() {
                mouvement = t;
            }
            // rien de neuf : on renvoie l'image de temps en temps, elle finit de devenir nette et sert aux nouveaux
            // (mais pas entre deux images d'un jeu qui tourne moins vite que nous : ce serait gâcher du débit)
            let repos = match t.saturating_sub(mouvement) {
                ..60_000 => REPOS,
                60_000..FINITION => periode,
                _ => REPOS,
            };
            let tous = pts.is_some() || t >= dernier + repos;
            if (s.source.vue().w, s.source.vue().h) == taille {
                let pts = pts.unwrap_or(t).max(dernier_pts + 1);
                let Scene { voies, source, peintre, carte, .. } = s;
                for v in voies.iter_mut() {
                    if !v.veut(tous, t, self.fps) {
                        continue;
                    }
                    v.donne(carte, peintre, source.vue(), pts, t);
                    dernier_pts = pts;
                }
                if tous {
                    dernier = t;
                }
            }
            if let Some((w, h, rgba)) = s.apercu.recolte(&s.carte) {
                (self.sortie)(Evenement::Apercu { w, h, rgba: rgba.into() });
            }
            if t >= dernier_apercu + APERCU {
                dernier_apercu = t;
                s.apercu.demande(&s.peintre, s.source.vue());
            }
        }
    }
}
