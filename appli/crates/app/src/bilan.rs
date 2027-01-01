//! Le bilan de fin de partie : ce que chacun a eu, et d'où venaient les soucis. Rien ne quitte le PC de l'hôte.
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Ce qu'on sait d'un pote pendant une seconde de partie.
pub struct Seconde {
    pub nom: String,
    pub hauteur: u32,
    /// images parties vers lui
    pub images: u32,
    pub sature: bool,
    pub direct: bool,
    /// même réseau que l'hôte : ne dit rien de la box
    pub proche: bool,
    /// ce que son appli raconte (images montrées, décodage en ms) ; pas de nouvelles du web
    pub chez_lui: Option<(f64, f64)>,
}

#[derive(Default)]
struct Ligne {
    nom: String,
    secondes: u32,
    hauteurs: Vec<(u32, u32)>, // (hauteur, secondes)
    images: u64,
    accrocs: u32,
    /// accrocs arrivés en même temps que ceux d'un autre
    ensemble: u32,
    avec_du_monde: bool,
    relais: u32,
    pc: u32,
}

#[derive(Default)]
pub struct Bilan(Vec<Ligne>);

/// En dessous, il n'y a rien à raconter.
const ASSEZ: u32 = 30;

impl Bilan {
    pub fn note(&mut self, l: &[Seconde]) {
        let loin = l.iter().filter(|s| !s.proche).count();
        let coinces = l.iter().filter(|s| !s.proche && s.sature).count();
        for s in l {
            let i = self.0.iter().position(|x| x.nom == s.nom).unwrap_or_else(|| {
                self.0.push(Ligne { nom: s.nom.clone(), ..Default::default() });
                self.0.len() - 1
            });
            let x = &mut self.0[i];
            x.secondes += 1;
            x.images += s.images as u64;
            match x.hauteurs.iter_mut().find(|h| h.0 == s.hauteur) {
                Some(h) => h.1 += 1,
                None => x.hauteurs.push((s.hauteur, 1)),
            }
            x.avec_du_monde |= loin > 1;
            x.relais += !s.direct as u32;
            if s.sature {
                x.accrocs += 1;
                x.ensemble += (!s.proche && coinces > 1 && coinces * 2 >= loin) as u32;
            } else if let Some((montrees, decode)) = s.chez_lui {
                // les images arrivent, mais il n'en montre pas les trois quarts
                x.pc += (s.images >= 20 && (montrees < s.images as f64 * 0.75 || decode > 1000.0 / s.images as f64)) as u32;
            }
        }
    }

    pub fn json(&self) -> Option<Value> {
        let l: Vec<_> = self.0.iter().filter(|x| x.secondes >= ASSEZ).collect();
        (!l.is_empty()).then(|| json!({"type": "bilan", "potes": l.iter().map(|x| json!({
            "nom": x.nom, "image": x.image(), "bien": x.cause().is_none(), "avis": x.cause().unwrap_or("Rien à signaler."),
        })).collect::<Vec<_>>()}))
    }

    /// À coller dans une conversation.
    pub fn texte(&self) -> String {
        let l: Vec<_> = self.0.iter().filter(|x| x.secondes >= ASSEZ).map(|x| {
            format!("- {} : {}. {}", x.nom, x.image(), x.cause().unwrap_or("Rien à signaler."))
        }).collect();
        format!("Bilan Canapé {}\n{}", crate::maj::moi().version, l.join("\n"))
    }
}

impl Ligne {
    fn image(&self) -> String {
        let mut h = self.hauteurs.clone();
        h.sort_by_key(|h| std::cmp::Reverse(h.1));
        let parts: Vec<_> = h.iter().map(|(h, s)| (h, (s * 100 + self.secondes / 2) / self.secondes)).filter(|x| x.1 > 0).take(3)
            .map(|(h, pc)| if pc >= 100 { format!("{h}p") } else { format!("{h}p {pc} %") }).collect();
        format!("{} min, {}, {} images/s, {} s d'accrocs", (self.secondes + 30) / 60, parts.join(" / "), self.images / self.secondes as u64, self.accrocs)
    }

    /// Ce qui l'a le plus gêné. On ne dit que ce que les mesures permettent de dire.
    fn cause(&self) -> Option<&'static str> {
        let part = |n: u32| n as f64 / self.secondes as f64;
        if part(self.relais) > 0.5 {
            Some("Pas de connexion directe entre vous : son réseau (ou le tien) la bloque, l'image passe mal.")
        } else if part(self.pc) > 0.1 && self.pc > self.accrocs {
            Some("Son PC avait du mal à suivre (ou Canapé était caché derrière autre chose). Ferme des applis chez lui, ou passe-le en Fluide.")
        } else if part(self.accrocs) < 0.02 || self.accrocs < 6 {
            None
        } else if self.ensemble * 2 > self.accrocs {
            Some("Ça coinçait chez plusieurs potes en même temps : plutôt ton wifi ou ta box. Un câble aiderait.")
        } else if self.avec_du_monde {
            Some("Ça ne coinçait que chez lui : plutôt sa connexion ou son wifi.")
        } else {
            Some("La connexion entre vous a coincé. Avec un seul pote, impossible de dire de quel côté.")
        }
    }
}

/// Le dernier mot de l'appli d'un pote ; trop vieux, il ne compte plus.
pub fn frais(s: &Option<(Instant, f64, f64)>) -> Option<(f64, f64)> {
    s.filter(|s| s.0.elapsed() < Duration::from_millis(2500)).map(|s| (s.1, s.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 200 s de partie ; `f` dit, à chaque seconde et pour chaque pote, s'il coince et ce que son PC montre.
    fn partie(n: usize, f: impl Fn(u32, usize) -> (bool, bool, Option<(f64, f64)>)) -> Vec<Option<&'static str>> {
        let mut b = Bilan::default();
        for t in 0..200 {
            let l: Vec<_> = (0..n).map(|i| {
                let (sature, direct, chez_lui) = f(t, i);
                Seconde { nom: format!("pote{i}"), hauteur: if sature { 720 } else { 1080 }, images: 60, sature, direct, proche: false, chez_lui }
            }).collect();
            b.note(&l);
        }
        assert_eq!(b.texte().lines().count(), n + 1);
        b.0.iter().map(Ligne::cause).collect()
    }

    fn dit(c: Option<&str>, mot: &str) {
        assert!(c.is_some_and(|c| c.contains(mot)), "{c:?} devrait parler de « {mot} »");
    }

    #[test]
    fn trouve_le_coupable() {
        let bien = Some((60., 4.));
        assert!(partie(4, |_, _| (false, true, bien)).iter().all(Option::is_none));
        let c = partie(4, |t, i| (i == 1 && t % 10 == 0, true, bien));
        assert!(c[0].is_none());
        dit(c[1], "sa connexion");
        for c in partie(4, |t, _| (t % 10 == 0, true, bien)) { dit(c, "ta box") }
        dit(partie(1, |t, _| (t % 10 == 0, true, bien))[0], "impossible de dire");
        let c = partie(2, |_, i| (false, true, if i == 0 { Some((22., 30.)) } else { bien }));
        dit(c[0], "Son PC");
        assert!(c[1].is_none());
        dit(partie(2, |_, _| (false, false, None))[0], "directe");
    }

    #[test]
    fn partie_trop_courte() {
        let mut b = Bilan::default();
        b.note(&[Seconde { nom: "a".into(), hauteur: 720, images: 60, sature: false, direct: true, proche: true, chez_lui: None }]);
        assert!(b.json().is_none() && Bilan::default().json().is_none());
    }

    #[test]
    fn resume_lisible() {
        let mut b = Bilan::default();
        for t in 0..600 {
            b.note(&[Seconde { nom: "Lina".into(), hauteur: if t < 60 { 720 } else { 1080 }, images: 58, sature: t < 3, direct: true, proche: false, chez_lui: None }]);
        }
        assert_eq!(b.0[0].image(), "10 min, 1080p 90 % / 720p 10 %, 58 images/s, 3 s d'accrocs");
    }
}
