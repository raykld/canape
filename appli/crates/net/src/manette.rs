//! Les manettes : c'est l'état complet qui voyage, numéroté, par datagrammes.
//!
//! L'invité garde les états que l'hôte n'a pas encore confirmés et les renvoie tous à chaque fois. Quand
//! seuls les sticks bougent, le nouvel état remplace le précédent ; quand un bouton change, on garde les deux.
//! Donc même si des paquets se perdent, chaque appui et chaque relâchement finit par arriver, dans l'ordre.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use bytes::Bytes;
use serde_json::{Value, json};

use crate::{MANETTE, MANETTE_VUE};

/// Un jeu à 60 images/s ne regarde la manette que toutes les 16,7 ms : un bouton garde donc chaque position
/// au moins ce temps-là, sinon un appui très court arriverait bien mais personne ne le verrait.
const TENUE: Duration = Duration::from_millis(20);
/// Au-delà on a trop de retard pour respecter `TENUE`.
const FILE_MAX: usize = 8;
const NON_CONFIRMES_MAX: usize = 40;
const TAILLE: usize = 18;
const DEBRANCHEE: u32 = 1 << 31;

/// Précision des manettes Xbox : 8 bits pour les gâchettes, 16 pour les sticks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Etat {
    boutons: u32,
    gachettes: [u8; 2],
    sticks: [i16; 4],
}

impl Etat {
    /// `{"t":"g","b":bits,"l":[lt,rt],"a":[lx,ly,rx,ry]}` ou `{"t":"gx"}`
    pub fn lit(v: &Value) -> Option<Etat> {
        match v.get("t")?.as_str()? {
            "gx" => Some(Etat { boutons: DEBRANCHEE, gachettes: [0; 2], sticks: [0; 4] }),
            "g" => {
                let f = |c: &str, i: usize, min: f64| Some(v.get(c)?.get(i)?.as_f64()?.clamp(min, 1.));
                Some(Etat {
                    boutons: v.get("b")?.as_f64()? as u32 & 0xF_FFFF,
                    gachettes: [(f("l", 0, 0.)? * 255.).round() as u8, (f("l", 1, 0.)? * 255.).round() as u8],
                    sticks: [axe(f("a", 0, -1.)?), axe(f("a", 1, -1.)?), axe(f("a", 2, -1.)?), axe(f("a", 3, -1.)?)],
                })
            }
            _ => None,
        }
    }

    pub fn json(&self) -> Value {
        if self.boutons & DEBRANCHEE != 0 {
            return json!({"t": "gx"});
        }
        json!({"t": "g", "b": self.boutons, "l": self.gachettes.map(|g| g as f64 / 255.),
               "a": self.sticks.map(|s| (s as f64 / 32767.).max(-1.))})
    }

    /// Tout ce qui s'appuie : les boutons, et les gâchettes à moitié enfoncées.
    fn touches(&self) -> u32 {
        self.boutons | ((self.gachettes[0] > 127) as u32) << 20 | ((self.gachettes[1] > 127) as u32) << 21
    }
}

fn axe(v: f64) -> i16 {
    (v * 32767.).round() as i16
}

/// Côté invité.
#[derive(Default)]
pub struct Envoi {
    num: u32,
    dernier: Option<Etat>,
    liste: VecDeque<(u32, Etat)>,
}

impl Envoi {
    /// Nouvel état : rend le paquet à envoyer tout de suite, ou rien si rien n'a changé.
    pub fn nouveau(&mut self, e: Etat) -> Option<Bytes> {
        if self.dernier.replace(e) == Some(e) {
            return None;
        }
        self.num += 1;
        if self.liste.back().is_some_and(|(_, d)| d.touches() == e.touches()) || self.liste.len() >= NON_CONFIRMES_MAX {
            self.liste.pop_back();
        }
        self.liste.push_back((self.num, e));
        self.paquet()
    }

    pub fn confirme(&mut self, d: &[u8]) {
        if let Ok([MANETTE_VUE, n @ ..]) = <&[u8; 5]>::try_from(d) {
            let vu = u32::from_le_bytes(*n);
            self.liste.retain(|(num, _)| *num > vu);
        }
    }

    /// Tout ce qui n'est pas confirmé.
    pub fn paquet(&self) -> Option<Bytes> {
        if self.liste.is_empty() {
            return None;
        }
        let mut b = vec![MANETTE];
        for (num, e) in &self.liste {
            b.extend_from_slice(&num.to_le_bytes());
            b.extend_from_slice(&e.boutons.to_le_bytes());
            b.extend_from_slice(&e.gachettes);
            e.sticks.iter().for_each(|s| b.extend_from_slice(&s.to_le_bytes()));
        }
        Some(b.into())
    }
}

/// Côté hôte.
#[derive(Default)]
pub struct Reception {
    vu: u32,
    file: VecDeque<Etat>,
    sorti: Option<(Etat, Instant)>,
    change: [Option<Instant>; 32],
}

pub enum Suite {
    Etat(Etat),
    Attends(Instant),
    Rien,
}

impl Reception {
    /// Rend la confirmation à renvoyer. Un paquet bizarre est ignoré.
    pub fn recoit(&mut self, d: &[u8]) -> Option<Bytes> {
        let corps = d.strip_prefix(&[MANETTE])?;
        if corps.is_empty() || corps.len() % TAILLE != 0 {
            return None;
        }
        for c in corps.chunks_exact(TAILLE) {
            let u32_a = |i: usize| u32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]);
            let num = u32_a(0);
            if num <= self.vu {
                continue; // déjà vu, ou arrivé dans le désordre
            }
            self.vu = num;
            let boutons = u32_a(4);
            let s = |i: usize| i16::from_le_bytes([c[10 + 2 * i], c[11 + 2 * i]]);
            let e = Etat {
                boutons: if boutons & DEBRANCHEE != 0 { DEBRANCHEE } else { boutons & 0xF_FFFF },
                gachettes: [c[8], c[9]],
                sticks: [s(0), s(1), s(2), s(3)],
            };
            if self.file.back().is_some_and(|d| d.touches() == e.touches()) || self.file.len() >= 64 {
                self.file.pop_back();
            }
            self.file.push_back(e);
        }
        let mut b = vec![MANETTE_VUE];
        b.extend_from_slice(&self.vu.to_le_bytes());
        Some(b.into())
    }

    /// Le prochain état à donner au jeu.
    pub fn suivant(&mut self, t: Instant) -> Suite {
        let Some(&e) = self.file.front() else { return Suite::Rien };
        let bouge = e.touches() ^ self.sorti.map_or(0, |(s, _)| s.touches());
        let mut pret = self.sorti.map(|(_, quand)| quand + Duration::from_millis(1)); // 1000 par seconde max
        if self.file.len() <= FILE_MAX {
            let tenues = self.change.iter().enumerate().filter(|(i, _)| bouge >> i & 1 != 0);
            pret = tenues.filter_map(|(_, c)| Some((*c)? + TENUE)).chain(pret).max();
        }
        if let Some(pret) = pret.filter(|p| *p > t) {
            return Suite::Attends(pret);
        }
        (0..32).filter(|i| bouge >> i & 1 != 0).for_each(|i| self.change[i] = Some(t));
        self.sorti = Some((e, t));
        self.file.pop_front();
        Suite::Etat(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(b: u32, x: f64) -> Etat {
        Etat::lit(&json!({"t": "g", "b": b, "l": [0, 0.25], "a": [x, 0, -1, 1]})).unwrap()
    }

    fn vide(r: &mut Reception, mut t: Instant) -> Vec<(Etat, Instant)> {
        let mut v = vec![];
        loop {
            match r.suivant(t) {
                Suite::Etat(e) => v.push((e, t)),
                Suite::Attends(q) => t = q,
                Suite::Rien => return v,
            }
        }
    }

    #[test]
    fn valeurs() {
        let v = json!({"t": "g", "b": 65537, "l": [1, 0], "a": [0.5, -1, 1, 0]});
        let r = Etat::lit(&v).unwrap().json();
        assert_eq!((&r["b"], r["l"][0].as_f64(), r["a"][1].as_f64()), (&json!(65537), Some(1.), Some(-1.)));
        assert!((r["a"][0].as_f64().unwrap() - 0.5).abs() < 1e-4);
        assert_eq!(Etat::lit(&json!({"t": "gx"})).unwrap().json(), json!({"t": "gx"}));
        for v in [json!(null), json!({"t": "g"}), json!({"t": "g", "b": 1, "l": [0], "a": [0, 0, 0, 0]}),
                  json!({"t": "g", "b": "1", "l": [0, 0], "a": [0, 0, 0, 0]}), json!({"t": 3}), json!({"t": "k", "c": "KeyA"})] {
            assert_eq!(Etat::lit(&v), None, "{v}");
        }
        // hors limites : on borne, pas de panique
        Etat::lit(&json!({"t": "g", "b": -5e300, "l": [9, -9], "a": [1e99, -1e99, 0, 0]})).unwrap().json();
    }

    #[test]
    fn appui_eclair_malgre_les_pertes() {
        let (mut e, mut r, t) = (Envoi::default(), Reception::default(), Instant::now());
        let _perdu = e.nouveau(g(1, 0.)).unwrap();
        let _perdu = e.nouveau(g(1, 0.3)).unwrap(); // le stick bouge : remplace le précédent
        let _perdu = e.nouveau(g(0, 0.4)).unwrap();
        let p = e.nouveau(g(0, 0.5)).unwrap();
        assert_eq!(p.len(), 1 + 2 * TAILLE);
        let ack = r.recoit(&p).unwrap();
        r.recoit(&p).unwrap(); // en double
        let s = vide(&mut r, t);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), [g(1, 0.3), g(0, 0.5)]);
        assert!(s[1].1 - s[0].1 >= TENUE, "le jeu doit avoir le temps de voir l'appui");
        e.confirme(&ack);
        assert_eq!(e.paquet(), None);
        assert_eq!(e.nouveau(g(0, 0.5)), None, "rien de neuf, rien à envoyer");
        let p = e.nouveau(Etat::lit(&json!({"t": "gx"})).unwrap()).unwrap();
        r.recoit(&p);
        assert_eq!(vide(&mut r, t + TENUE * 5)[0].0.json(), json!({"t": "gx"}));
    }

    #[test]
    fn paquets_hostiles() {
        let mut r = Reception::default();
        for d in [&[][..], &[4], &[4; 18], &[4; 20], &[5; 19]] {
            assert!(r.recoit(d).is_none());
        }
        for i in 0..5000u32 {
            let mut d = vec![255; 1 + TAILLE];
            d[0] = MANETTE;
            d[1..5].copy_from_slice(&(i + 1).to_le_bytes());
            d[5..9].copy_from_slice(&i.to_le_bytes());
            r.recoit(&d);
        }
        assert!(r.file.len() <= 64);
        vide(&mut r, Instant::now());
    }

    #[test]
    fn longue_panne() {
        // 200 appuis sans la moindre confirmation : le paquet reste petit et l'état final est le bon
        let (mut e, mut r) = (Envoi::default(), Reception::default());
        let p = (0..200).filter_map(|i| e.nouveau(g(i % 2, 0.1))).last().unwrap();
        assert!(p.len() < 1000);
        r.recoit(&p);
        assert_eq!(vide(&mut r, Instant::now()).last().unwrap().0, g(1, 0.1));
    }
}
