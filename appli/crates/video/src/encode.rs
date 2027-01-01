//! Un encodeur = une image NV12 déjà sur la carte entre, ses bits sortent. NVENC en direct si la carte est une NVIDIA
//! (0,1 à 0,5 dB de mieux que Media Foundation à débit égal, cadence changée en marche), sinon Media Foundation (AMD, Intel...).
use anyhow::Result;
use bytes::Bytes;
use std::sync::OnceLock;

use crate::carte::Carte;
use crate::peintre::Nv12;
use crate::{Codec, mf, nvenc};

pub struct Bits {
    pub pts: u64,
    pub cle: bool,
    pub data: Bytes,
}

#[derive(Clone, Copy, Debug)]
pub struct Demande {
    pub codec: Codec,
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub debit: u32,
}

pub trait Encodeur: Send {
    /// Encode l'image n° `i` du lot donné à l'ouverture. Bloque jusqu'à ce que les bits soient prêts.
    fn encode(&mut self, i: usize, pts: u64, cle: bool, sortie: &mut dyn FnMut(Bits)) -> Result<()>;
    /// Change le débit et la cadence en marche. `false` : il faut recréer l'encodeur.
    fn regle(&mut self, debit: u32, fps: u32) -> Result<bool>;
    fn nom(&self) -> &'static str;
}

/// Impose un encodeur, pour les mesures.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Moteur {
    Auto,
    Nvenc,
    MediaFoundation,
}

pub fn ouvre(carte: &Carte, images: &[Nv12], d: Demande, moteur: Moteur, finesse: Option<nvenc::Finesse>) -> Result<Box<dyn Encodeur>> {
    if moteur == Moteur::Nvenc || (moteur == Moteur::Auto && carte.nvidia) {
        match nvenc::Nvenc::new(carte, images, d, finesse.unwrap_or(nvenc::Finesse::pour(d.codec))) {
            Ok(e) => return Ok(Box::new(e)),
            Err(e) if moteur == Moteur::Nvenc => return Err(e),
            Err(_) => {} // vieux driver, trop de sessions ouvertes... : Media Foundation prend le relais
        }
    }
    Ok(Box::new(mf::Mf::new(carte, images, d)?))
}

/// Les codecs que la carte encode vraiment : on ouvre un petit encodeur de chaque pour en être sûr.
pub fn codecs() -> Vec<Codec> {
    static C: OnceLock<Vec<Codec>> = OnceLock::new();
    C.get_or_init(|| {
        let essai = || -> Result<Vec<Codec>> {
            // la carte de l'écran principal : c'est elle qui encodera
            let s = crate::carte::sorties().unwrap_or_default();
            let carte = Carte::new(s.first().map(|s| &s.carte))?;
            let images = [Nv12::new(&carte, 640, 360)?];
            Ok([Codec::H264, Codec::Hevc, Codec::Av1]
                .into_iter()
                .filter(|&codec| ouvre(&carte, &images, Demande { codec, w: 640, h: 360, fps: 60, debit: 2_000_000 }, Moteur::Auto, None).is_ok())
                .collect())
        };
        essai().unwrap_or_default()
    })
    .clone()
}
