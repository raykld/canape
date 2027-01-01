//! Le réseau de Canapé, sur iroh : QUIC chiffré, en direct entre les PC quand c'est possible.
//!
//! - contrôle : un flux dans les deux sens, ouvert par l'invité. Fiable, dans l'ordre.
//! - vidéo    : un flux par image, de l'hôte vers l'invité (voir `video.rs`)
//! - son      : un datagramme par paquet Opus, jamais renvoyé
//! - manette  : datagrammes numérotés, renvoyés tant que l'hôte n'a pas confirmé (voir `manette.rs`)

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use serde_json::Value;

mod controle;
mod controleur;
mod freins;
mod hote;
mod invitation;
mod invite;
mod manette;
mod secours;
mod signature;
#[cfg(test)]
mod tests;
mod transport;
mod video;

pub use hote::Hote;
pub use invitation::{hote_de, trouve_invitation};
pub use invite::Invite;
pub use signature::{numero, signe, version_signee};
#[doc(hidden)]
pub use transport::{Banc, Controleur};

#[derive(Default, Clone)]
pub struct Reglages {
    pub max_invites: usize,
    /// Tests : ni relais ni découverte publique, l'invitation contient alors toutes les adresses de ce PC.
    pub local_seulement: bool,
    /// L'identité de ce canapé (32 octets secrets), toujours la même pour que les potes le retrouvent. `None` : jetable.
    pub cle: Option<[u8; 32]>,
    /// Les potes enregistrés, qui entrent sans code : leurs identités, prouvées par le chiffrement.
    pub amis: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum DeInvite {
    /// `qui` : son identité. `appli` : sa version de Canapé, vide si elle est trop vieille pour garder une identité.
    Arrive { id: u32, nom: String, qui: String, ami: bool, appli: String },
    Json { id: u32, v: Value },
    Manette { id: u32, v: Value },
    ImageCle { id: u32 },
    Parti { id: u32 },
}

#[derive(Debug, Clone)]
pub enum DeHote {
    Entre,
    Refuse(String),
    Json(Value),
    Video(Bytes),
    Son(Bytes),
    Coupe(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lien {
    pub rtt_ms: f32,
    /// En direct, sans passer par un relais.
    pub direct: bool,
    /// Débit vraiment livré pendant la dernière seconde.
    pub mbps: f32,
    /// Retard pris par les images en plus du trajet normal : c'est la file d'attente.
    pub retard_ms: f32,
    /// La connexion ne suit pas (reste vrai 2 s après le dernier souci, pour qu'on ait le temps de le voir).
    pub sature: bool,
}

/// Version du protocole : hôte et invité doivent avoir la même.
const VERSION: u64 = 1;
const ALPN: &[u8] = b"canape/1";
/// Pour télécharger la version de l'hôte, sur une connexion à part : la partie ne l'attend jamais.
const ALPN_MAJ: &[u8] = b"canape-maj/1";
/// Un Canapé plus gros que ça n'existe pas.
const MAJ_MAX: usize = 80 << 20;

// premier octet de chaque morceau (1 et 2 : voir CONTRAT.md)
const VIDEO: u8 = 1;
const SON: u8 = 2;
const MANETTE: u8 = 4;
const MANETTE_VUE: u8 = 5;

/// Une image plus grosse que ça n'existe pas (une image clé en 1440p fait moins de 1 Mo).
const IMAGE_MAX: usize = 8 << 20;

// codes de fermeture de la connexion
const FIN: u32 = 0;
const REFUS: u32 = 1;
const VIRE: u32 = 2;
/// Code d'annulation d'un flux vidéo : image périmée.
const PERIMEE: u32 = 3;

/// Un verrou qui survit à une panique ailleurs : une erreur ne doit jamais faire tomber la session.
fn verrou<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.
}

/// Ce qui nous intéresse dans l'entête vidéo de CONTRAT.md.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Entete {
    cle: bool,
    seq: u32,
    flux: u32,
    pts_us: u64,
}

impl Entete {
    fn lit(b: &[u8]) -> Option<Entete> {
        if b.len() < 24 || b.len() > IMAGE_MAX || b[0] != VIDEO {
            return None;
        }
        let u32_a = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        Some(Entete {
            cle: b[1] & 1 != 0,
            seq: u32_a(8),
            flux: u32_a(12),
            pts_us: u32_a(16) as u64 | (u32_a(20) as u64) << 32,
        })
    }

    /// Cette image P peut-elle suivre celle-là ?
    fn suit(&self, avant: Option<(u32, u32)>) -> bool {
        avant == Some((self.flux, self.seq.wrapping_sub(1)))
    }
}
