//! Canapé, l'image : capture de l'écran, réduction et encodage, tout sur la carte graphique.
mod bits;
mod carte;
mod ecran;
mod encode;
mod mf;
mod moteur;
mod nvapi;
mod nvenc;
mod peintre;
mod voie;

pub use bits::chaine_codec;

use anyhow::{Context, Result};
use bytes::Bytes;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use encode::Moteur;
use moteur::{Ordre, Pilote, borne_fps};

type Sortie = Arc<dyn Fn(Evenement) + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Codec {
    H264 = 1,
    Hevc = 2,
    Av1 = 3,
}

pub struct Ecran {
    pub id: String,
    pub nom: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub principal: bool,
}

/// Les écrans branchés, le principal d'abord. Pixels physiques, coordonnées du bureau virtuel.
pub fn ecrans() -> Result<Vec<Ecran>> {
    Ok(carte::sorties()?.into_iter().map(|s| s.ecran).collect())
}

/// Ceux que la carte graphique encode vraiment (testés une fois, puis retenus).
pub fn codecs() -> Vec<Codec> {
    encode::codecs()
}

pub enum Source {
    /// L'identifiant d'un écran (`Ecran::id`).
    Ecran(String),
    /// Image de test animée, dessinée sur la carte : une fausse partie de jeu, avec son numéro en haut à gauche.
    Mire { w: u32, h: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Cle {
    pub hauteur: u32,
    pub codec: Codec,
    /// Une image sur deux : 30 par seconde quand la capture est à 60. Sans effet si elle est déjà à 30.
    pub demi: bool,
    /// la même image avec moins de débit, pour ceux dont la connexion est nettement plus lente
    pub lent: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reglage {
    pub cle: Cle,
    pub debit: u32, // bit/s
}

pub struct Image {
    pub cle: Cle,
    pub flux: u32,
    pub seq: u32,
    pub image_cle: bool,
    pub w: u16,
    pub h: u16,
    pub pts_us: u64,
    pub encode_us: u32, // capture -> bits prêts
    pub data: Bytes,
}

pub enum Evenement {
    Image(Image),
    Apercu { w: u16, h: u16, rgba: Bytes },
    Arret(String),
}

/// La capture en cours. `sortie` est appelée depuis les threads de capture et d'encodage : elle doit rendre la main vite,
/// et ne jamais lâcher la `Capture` elle-même. Drop = tout s'arrête, et plus rien ne sort après.
pub struct Capture {
    ordres: Option<mpsc::Sender<Ordre>>,
    fil: Option<JoinHandle<()>>,
}

impl Capture {
    pub fn demarre(source: Source, fps: u32, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> Result<Capture> {
        Self::demarre_avec(source, fps, Moteur::Auto, sortie)
    }

    #[doc(hidden)]
    pub fn demarre_avec(source: Source, fps: u32, moteur: Moteur, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> Result<Capture> {
        let (ordres, recu) = mpsc::channel();
        let (pret, attend) = mpsc::channel();
        let p = Pilote { source, fps: borne_fps(fps), moteur, sortie: Arc::new(sortie), ordres: recu, reglages: vec![], panne: false, refus: 0 };
        let fil = std::thread::Builder::new().name("capture".into()).spawn(move || p.tourne(pret))?;
        let c = Capture { ordres: Some(ordres), fil: Some(fil) };
        attend.recv().context("la capture n'a pas démarré")??;
        Ok(c)
    }

    fn ordre(&self, o: Ordre) {
        if let Some(s) = &self.ordres {
            _ = s.send(o);
        }
    }

    /// La liste voulue : crée, retire, change le débit sans recréer l'encodeur.
    pub fn flux(&self, reglages: &[Reglage]) {
        self.ordre(Ordre::Flux(reglages.to_vec()));
    }

    /// Demande une image clé (4 par seconde au plus, les demandes trop proches sont regroupées).
    pub fn image_cle(&self, cle: Cle) {
        self.ordre(Ordre::ImageCle(cle));
    }

    pub fn fps(&self, fps: u32) {
        self.ordre(Ordre::Fps(fps));
    }

    /// Pour les tests : fait comme si la carte graphique avait planté.
    #[doc(hidden)]
    pub fn panne(&self) {
        self.ordre(Ordre::Panne);
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.ordres = None; // le thread voit le canal fermé et range tout
        if let Some(f) = self.fil.take() {
            _ = f.join();
        }
    }
}

/// Pour les mesures (examples/mesure.rs) seulement.
#[doc(hidden)]
pub mod banc {
    pub use crate::carte::{Carte, Minuterie, maintenant, priorite_programme, priorite_thread, sorties};
    pub use crate::encode::{Bits, Demande, Encodeur, Moteur, ouvre};
    pub use crate::ecran::{Duplication, Prise, trouve};
    pub use crate::nvenc::Finesse;
    pub use crate::peintre::{Nv12, Peintre, Reduction, Toile, relit_nv12};
}
