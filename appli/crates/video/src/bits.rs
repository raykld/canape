//! Lecture des bits qui sortent des encodeurs : morceaux Annex B, OBU, images clés, nom du codec pour WebCodecs.
use crate::Codec;

/// Les NAL d'un flux Annex B : (début du code de départ, début de la NAL, fin).
pub fn nals(d: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut v: Vec<(usize, usize, usize)> = vec![];
    let mut i = 0;
    while i + 3 <= d.len() {
        if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 {
            let debut = if i > 0 && d[i - 1] == 0 { i - 1 } else { i };
            if let Some(n) = v.last_mut() {
                n.2 = debut;
            }
            v.push((debut, i + 3, d.len()));
            i += 3;
        } else {
            i += 1;
        }
    }
    v.retain(|n| n.1 < n.2);
    v
}

/// Les OBU d'un morceau AV1 : (genre, début, début du contenu, fin). S'arrête à la première incohérence.
pub fn obus(d: &[u8]) -> Vec<(u8, usize, usize, usize)> {
    let mut v = vec![];
    let mut i = 0;
    while i < d.len() {
        let debut = i;
        let tete = d[i];
        i += 1 + (tete >> 2 & 1) as usize;
        let mut taille = d.len().saturating_sub(i);
        if tete & 2 != 0 {
            let (mut t, mut dec) = (0u64, 0);
            loop {
                let Some(&o) = d.get(i) else { return v };
                i += 1;
                t |= ((o & 0x7f) as u64) << dec;
                dec += 7;
                if o & 0x80 == 0 || dec > 49 {
                    break;
                }
            }
            taille = t as usize;
        }
        if i > d.len() || taille > d.len() - i {
            return v;
        }
        v.push((tete >> 3 & 15, debut, i, i + taille));
        i += taille;
    }
    v
}

const OBU_SEQUENCE: u8 = 1;

fn genre(codec: Codec, nal: u8) -> u8 {
    if codec == Codec::H264 { nal & 31 } else { nal >> 1 & 63 }
}

fn est_params(codec: Codec, g: u8) -> bool {
    if codec == Codec::H264 { g == 7 || g == 8 } else { (32..=34).contains(&g) }
}

/// Une image clé est-elle dans ce morceau ?
pub fn est_cle(codec: Codec, d: &[u8]) -> bool {
    match codec {
        // l'en-tête de séquence n'est répété que devant les images clés
        Codec::Av1 => obus(d).iter().any(|o| o.0 == OBU_SEQUENCE),
        _ => nals(d).iter().any(|n| match codec {
            Codec::H264 => genre(codec, d[n.1]) == 5,
            _ => (16..=21).contains(&genre(codec, d[n.1])),
        }),
    }
}

/// Garde les derniers VPS/SPS/PPS vus et les remet devant une image clé qui ne les aurait pas (Media Foundation).
#[derive(Default)]
pub struct Params(Vec<u8>);

impl Params {
    pub fn complete(&mut self, codec: Codec, d: &[u8]) -> Option<Vec<u8>> {
        if codec == Codec::Av1 {
            return None;
        }
        let l = nals(d);
        let vus: Vec<u8> = l.iter().filter(|n| est_params(codec, genre(codec, d[n.1]))).flat_map(|n| &d[n.0..n.2]).copied().collect();
        if !vus.is_empty() {
            self.0 = vus;
            return None;
        }
        if self.0.is_empty() || !est_cle(codec, d) {
            return None;
        }
        // l'éventuel délimiteur (AUD) doit rester tout devant
        let aud = if codec == Codec::H264 { 9 } else { 35 };
        let coupe = l.first().filter(|n| genre(codec, d[n.1]) == aud).map_or(0, |n| n.2);
        Some([&d[..coupe], &self.0, &d[coupe..]].concat())
    }
}

/// Lecteur de bits, sans les octets anti-code-de-départ (00 00 03).
struct Lecteur {
    d: Vec<u8>,
    p: usize,
}

impl Lecteur {
    fn nal(d: &[u8]) -> Self {
        let mut v = Vec::with_capacity(d.len());
        for (i, &o) in d.iter().enumerate() {
            if !(o == 3 && i >= 2 && d[i - 1] == 0 && d[i - 2] == 0) {
                v.push(o);
            }
        }
        Self { d: v, p: 0 }
    }

    fn u(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = v << 1 | (*self.d.get(self.p / 8)? >> (7 - self.p % 8) & 1) as u32;
            self.p += 1;
        }
        Some(v)
    }
}

/// Le nom à donner à `VideoDecoder.configure` (WebCodecs), lu dans les vrais en-têtes d'une image clé.
pub fn chaine_codec(codec: Codec, d: &[u8]) -> Option<String> {
    match codec {
        Codec::H264 => {
            let n = nals(d).into_iter().find(|n| d[n.1] & 31 == 7)?;
            let s = d.get(n.1 + 1..n.1 + 4)?;
            Some(format!("avc1.{:02X}{:02X}{:02X}", s[0], s[1], s[2]))
        }
        Codec::Hevc => {
            let n = nals(d).into_iter().find(|n| d[n.1] >> 1 & 63 == 33)?;
            let mut l = Lecteur::nal(d.get(n.1 + 2..n.2)?);
            l.u(8)?; // vps, sous-couches, emboîtement
            let (espace, tier, profil) = (l.u(2)?, l.u(1)?, l.u(5)?);
            let compat = l.u(32)?.reverse_bits();
            let mut contraintes = vec![];
            for _ in 0..6 {
                contraintes.push(l.u(8)?);
            }
            let niveau = l.u(8)?;
            while contraintes.last() == Some(&0) {
                contraintes.pop();
            }
            let espace = ["", "A", "B", "C"][espace as usize];
            let suite: String = contraintes.iter().map(|c| format!(".{c:X}")).collect();
            Some(format!("hev1.{espace}{profil}.{compat:X}.{}{niveau}{suite}", if tier == 1 { "H" } else { "L" }))
        }
        Codec::Av1 => {
            let o = obus(d).into_iter().find(|o| o.0 == OBU_SEQUENCE)?;
            let mut l = Lecteur { d: d.get(o.2..o.3)?.to_vec(), p: 0 };
            let profil = l.u(3)?;
            l.u(1)?;
            let (mut niveau, mut tier) = (0, 0);
            if l.u(1)? == 1 {
                niveau = l.u(5)?; // en-tête réduit (image seule)
            } else {
                let mut modele = 0;
                if l.u(1)? == 1 {
                    l.u(32)?;
                    l.u(32)?;
                    if l.u(1)? == 1 {
                        while l.u(1)? == 0 {} // uvlc
                        return None; // cadence par image variable : aucun encodeur ne le fait ici
                    }
                    if l.u(1)? == 1 {
                        modele = l.u(5)? + 1;
                        l.u(32)?;
                        l.u(10)?;
                    }
                }
                let delai = l.u(1)?;
                for i in 0..=l.u(5)? {
                    l.u(12)?;
                    let n = l.u(5)?;
                    let t = if n > 7 { l.u(1)? } else { 0 };
                    if i == 0 {
                        (niveau, tier) = (n, t);
                    }
                    if modele > 0 && l.u(1)? == 1 {
                        l.u(modele)?;
                        l.u(modele)?;
                        l.u(1)?;
                    }
                    if delai == 1 && l.u(1)? == 1 {
                        l.u(4)?;
                    }
                }
            }
            Some(format!("av01.{profil}.{niveau:02}{}.08", if tier == 1 { "H" } else { "M" }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annexb() {
        let sps = [0, 0, 0, 1, 0x67, 0x64, 0, 0x2a, 9];
        let pps = [0, 0, 1, 0x68, 1, 2];
        let idr = [0, 0, 1, 0x65, 4, 5, 6];
        let p = [0, 0, 0, 1, 0x41, 7];
        let complet = [&sps[..], &pps, &idr].concat();
        assert_eq!(nals(&complet).len(), 3);
        assert_eq!(nals(&complet)[0], (0, 4, 9));
        assert!(est_cle(Codec::H264, &complet) && !est_cle(Codec::H264, &p));
        assert_eq!(chaine_codec(Codec::H264, &complet).as_deref(), Some("avc1.64002A"));
        let mut params = Params::default();
        assert!(params.complete(Codec::H264, &complet).is_none());
        assert!(params.complete(Codec::H264, &p).is_none());
        assert_eq!(params.complete(Codec::H264, &idr).as_deref(), Some(&complet[..]));
        let aud = [&[0, 0, 0, 1, 9, 0x10][..], &idr].concat();
        assert_eq!(params.complete(Codec::H264, &aud).unwrap(), [&[0, 0, 0, 1, 9, 0x10][..], &sps, &pps, &idr].concat());
    }

    #[test]
    fn debris() {
        // rien de tout ça ne doit planter
        for l in 0..40usize {
            for g in 0..=255u8 {
                let d: Vec<u8> = (0..l).map(|i| g.wrapping_mul(i as u8 + 1) ^ (i as u8 >> 1)).collect();
                for c in [Codec::H264, Codec::Hevc, Codec::Av1] {
                    est_cle(c, &d);
                    chaine_codec(c, &d);
                    Params::default().complete(c, &d);
                }
            }
        }
    }
}
