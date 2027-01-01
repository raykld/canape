//! Réparer une image sans rien redemander à l'hôte, comme Parsec et Moonlight : sur un wifi qui perd des paquets, attendre le renvoi coûte
//! un aller-retour presque à chaque image (mesures dans `examples/banc`).
//!
//! Le flux d'une image devient une suite de cases de 256 octets : celles de l'image, puis celles de secours (Reed-Solomon). Autant de cases
//! que l'image en a, n'importe lesquelles, suffisent à la refaire ; l'invité arrête alors le flux avec `DEJA`.
//! Chaque case répète l'entête : on ne sait pas laquelle se perdra.

use bytes::Bytes;
use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};

use crate::IMAGE_MAX;

const CASE: usize = 256;
const TETE: usize = 8;
const UTILE: usize = CASE - TETE;
const MARQUE: [u8; 2] = [0xC5, 0x9E];
/// L'invité a déjà toute l'image : ce n'est pas un abandon.
pub const DEJA: u32 = 77;
/// À partir de cette version, l'invité sait lire les cases.
pub const DEPUIS: [u32; 3] = [0, 2, 6];

/// Combien de cases de secours, pour cette part de paquets perdus : de quoi couvrir presque toutes les images, pas la pire.
fn combien(octets: usize, pertes: f64) -> usize {
    let perdus = octets as f64 / 1250.0 * pertes;
    let cases = octets.div_ceil(UTILE);
    // un paquet touche jusqu'à 6 cases
    (((perdus + 3.0 * perdus.sqrt() + 1.0) * 6.0) as usize).min(cases / 3 + 6)
}

/// L'image et son secours, prêts à partir. `None` si elle est trop grosse pour que ça vaille le coup.
pub fn protege(image: &[u8], pertes: f64) -> Option<Bytes> {
    let (k, m) = (image.len().div_ceil(UTILE), combien(image.len(), pertes));
    if image.is_empty() || k + m > 8192 {
        return None;
    }
    let mut sortie = Vec::with_capacity((k + m) * CASE);
    let mut case = |corps: &[u8]| {
        sortie.extend_from_slice(&MARQUE);
        sortie.extend_from_slice(&(image.len() as u32).to_le_bytes());
        sortie.extend_from_slice(&(m as u16).to_le_bytes());
        sortie.extend_from_slice(corps);
        sortie.resize(sortie.len().next_multiple_of(CASE), 0);
    };
    let mut e = ReedSolomonEncoder::new(k, m, UTILE).ok()?;
    let mut derniere = [0; UTILE];
    for c in image.chunks(UTILE) {
        case(c);
        if c.len() == UTILE {
            e.add_original_shard(c).ok()?;
        } else {
            derniere[..c.len()].copy_from_slice(c);
            e.add_original_shard(derniere).ok()?;
        }
    }
    e.encode().ok()?.recovery_iter().for_each(case);
    Some(sortie.into())
}

/// Un flux qui arrive par bouts, dans n'importe quel ordre.
#[derive(Default)]
pub struct Recolte {
    tout: Vec<u8>,
    /// octets reçus dans chaque case
    cases: Vec<u16>,
    pleines: usize,
    forme: Option<(usize, usize)>, // (longueur de l'image, cases de secours)
}

impl Recolte {
    /// Range un bout. Rend l'image dès qu'on a de quoi la refaire.
    /// (la bibliothèque ne donne jamais deux fois les mêmes octets)
    pub fn range(&mut self, debut: u64, bout: &[u8]) -> Option<Bytes> {
        let debut = usize::try_from(debut).ok()?;
        let fin = debut.checked_add(bout.len()).filter(|f| *f <= 2 * IMAGE_MAX)?;
        if self.tout.len() < fin {
            self.tout.resize(fin, 0);
            self.cases.resize(fin.div_ceil(CASE), 0);
        }
        self.tout[debut..fin].copy_from_slice(bout);
        let mut d = debut;
        while d < fin {
            let (i, f) = (d / CASE, fin.min((d / CASE + 1) * CASE));
            self.cases[i] += (f - d) as u16;
            if self.cases[i] as usize == CASE {
                self.pleines += 1;
                if self.forme.is_none() { self.forme = Self::forme(&self.tout[i * CASE..][..CASE]) }
            }
            d = f;
        }
        let (octets, m) = self.forme?;
        let k = octets.div_ceil(UTILE);
        (self.pleines >= k).then(|| self.refait(octets, k, m)).flatten()
    }

    fn forme(case: &[u8]) -> Option<(usize, usize)> {
        let octets = u32::from_le_bytes(case[2..6].try_into().ok()?) as usize;
        let m = u16::from_le_bytes(case[6..8].try_into().ok()?) as usize;
        (case[..2] == MARQUE && (1..=IMAGE_MAX).contains(&octets) && m > 0 && octets.div_ceil(UTILE) + m <= 8192).then_some((octets, m))
    }

    fn refait(&self, octets: usize, k: usize, m: usize) -> Option<Bytes> {
        // un flux ordinaire peut contenir la marque par hasard, mais pas dans toutes ses cases
        let bonnes: Vec<usize> = (0..self.cases.len().min(k + m)).filter(|&i| self.cases[i] as usize == CASE).collect();
        if bonnes.len() < k || bonnes.iter().any(|&i| Self::forme(&self.tout[i * CASE..][..CASE]) != Some((octets, m))) {
            return None;
        }
        let corps = |i: usize| &self.tout[i * CASE + TETE..][..UTILE];
        let mut image = vec![0; k * UTILE];
        let ici = bonnes.iter().take_while(|&&i| i < k).count();
        for &i in &bonnes[..ici] {
            image[i * UTILE..][..UTILE].copy_from_slice(corps(i));
        }
        if ici < k {
            let mut d = ReedSolomonDecoder::new(k, m, UTILE).ok()?;
            for &i in &bonnes {
                if i < k { d.add_original_shard(i, corps(i)) } else { d.add_recovery_shard(i - k, corps(i)) }.ok()?;
            }
            for (i, c) in d.decode().ok()?.restored_original_iter() {
                image[i * UTILE..][..UTILE].copy_from_slice(c);
            }
        }
        image.truncate(octets);
        Some(image.into())
    }

    /// Le flux est fini, sans cases : un flux ordinaire, tel quel.
    pub fn fini(self) -> Bytes {
        self.tout.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::RngExt;
    use rand::seq::SliceRandom;

    /// Envoie par paquets de 1200 octets, en en perdant, dans le désordre. Vrai si l'image est refaite (et elle est alors juste).
    fn essai(octets: usize, pertes: f64) -> (bool, f64) {
        let mut r = rand::rng();
        let image: Vec<u8> = (0..octets).map(|_| r.random()).collect();
        let flux = protege(&image, pertes).unwrap();
        let mut paquets: Vec<(u64, Bytes)> = (0..flux.len()).step_by(1200).map(|d| (d as u64, flux.slice(d..flux.len().min(d + 1200)))).collect();
        paquets.retain(|_| r.random::<f64>() >= pertes);
        paquets.shuffle(&mut r);
        let mut c = Recolte::default();
        let refait = paquets.iter().find_map(|(d, b)| c.range(*d, b));
        if let Some(i) = &refait {
            assert!(i[..] == image[..], "image refaite de travers");
        }
        (refait.is_some(), flux.len() as f64 / octets as f64)
    }

    #[test]
    fn repare_presque_tout() {
        for octets in [30, 248, 249, 5_000, 27_000, 54_000, 250_000] {
            for pertes in [0.003, 0.02, 0.05] {
                let l: Vec<_> = (0..300).map(|_| essai(octets, pertes)).collect();
                let part = l.iter().filter(|x| x.0).count() as f64 / 300.0;
                println!("{octets} octets, {:.1} % de pertes : {:.1} % refaites, {:.0} % de plus à envoyer", pertes * 100.0, part * 100.0, (l[0].1 - 1.0) * 100.0);
                assert!(part > 0.9);
            }
        }
    }

    #[test]
    fn flux_ordinaire_ou_menteur() {
        let image: Vec<u8> = (0..9000u32).map(|i| i as u8).collect();
        let mut c = Recolte::default();
        assert!(c.range(5000, &image[5000..]).is_none() && c.range(0, &image[..5000]).is_none());
        assert_eq!(c.fini()[..], image[..]);
        let mut r = rand::rng();
        for _ in 0..2000 {
            let mut c = Recolte::default();
            let mut b: Vec<u8> = (0..r.random_range(1..2000)).map(|_| r.random_range(0..4)).collect();
            for i in (0..b.len().saturating_sub(8)).step_by(CASE) {
                b[i..i + 2].copy_from_slice(&MARQUE);
            }
            let _ = c.range(r.random_range(0..3000), &b);
        }
        assert!(Recolte::default().range(u64::MAX - 3, &[1; 9]).is_none());
    }

    /// cargo test --release -p canape-net vitesse -- --ignored --nocapture
    #[test]
    #[ignore]
    fn vitesse() {
        let image = vec![7u8; 54_000];
        let t = std::time::Instant::now();
        let flux = (0..500).map(|_| protege(&image, 0.02).unwrap()).last().unwrap();
        println!("protéger : {:?} par image, {} octets", t.elapsed() / 500, flux.len());
        let t = std::time::Instant::now();
        for _ in 0..500 {
            let mut c = Recolte::default();
            assert!((0..flux.len()).step_by(1200).filter(|d| ![2400, 24_000].contains(d)).any(|d| c.range(d as u64, &flux[d..flux.len().min(d + 1200)]).is_some()));
        }
        println!("réparer : {:?} par image", t.elapsed() / 500);
    }
}
