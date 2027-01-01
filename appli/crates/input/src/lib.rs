//! Ce que font les invités, rejoué sur le PC du jeu : manettes Xbox virtuelles, clavier, souris.
//! Tout ce qui entre ici vient du réseau, donc rien n'est supposé vrai.
mod bus;
mod clavier;
mod manette;
#[cfg(test)]
mod essais;

use clavier::Geste;
use manette::Manette;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

/// Le driver des manettes répond-il ? Sinon, une phrase à montrer à l'hôte.
pub fn manettes() -> Result<(), String> {
    bus::Bus::ouvre().map(drop).map_err(manette::phrase)
}

/// Les manettes des invités ressemblent à des PS4 (ou à des Xbox) pour le jeu. Prend effet tout de suite.
pub fn playstation(oui: bool) {
    manette::PS4.store(oui, std::sync::atomic::Ordering::Relaxed);
}

/// L'écran partagé, en pixels physiques sur le bureau virtuel : c'est là-dedans que la souris absolue se déplace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Les commandes d'un invité. En la jetant, tout est relâché et sa manette se débranche.
pub struct Commandes {
    autorise: bool, // clavier et souris, à autoriser personne par personne
    zone: Option<Zone>, // sans zone : l'écran principal
    touches: BTreeSet<u16>,
    boutons: BTreeSet<u8>,
    reste: [f64; 3], // bouts de pixel et de cran pas encore envoyés : x, y, molette
    manette: Manette,
}

impl Default for Commandes {
    fn default() -> Self {
        Self::new()
    }
}

impl Commandes {
    pub fn new() -> Self {
        Commandes { autorise: false, zone: None, touches: BTreeSet::new(), boutons: BTreeSet::new(), reste: [0.; 3], manette: Manette::new() }
    }

    /// Un évènement de l'invité. Ce qui est incomplet ou absurde est ignoré.
    pub fn traite(&mut self, e: &Value) {
        match e["t"].as_str() {
            Some("g") => {
                let Some(b) = nombre(&e["b"]) else { return };
                let n = |v: &Value, i: usize, min: f64| nombre(&v[i]).unwrap_or(0.).clamp(min, 1.);
                let g = |i| (n(&e["l"], i, 0.) * 255.).round() as u8;
                // le navigateur compte vers le bas, XInput vers le haut
                let a = |i, sens: f64| (n(&e["a"], i, -1.) * 32767. * sens).round() as i16;
                let bits = if (0. ..4294967296.).contains(&b) { b as u32 } else { 0 };
                self.manette.etat(bits, [g(0), g(1)], [a(0, 1.), a(1, -1.), a(2, 1.), a(3, -1.)]);
            }
            Some("gx") => self.manette.debranche(),
            Some("up") => self.relache(),
            Some(t) if self.autorise => self.clavier_souris(t, e),
            _ => {}
        }
    }

    fn clavier_souris(&mut self, t: &str, e: &Value) {
        let bas = e["d"].as_bool().or(nombre(&e["d"]).map(|d| d != 0.));
        match t {
            "m" => if let (Some(x), Some(y)) = (nombre(&e["x"]), nombre(&e["y"])) {
                clavier::fais(Geste::Va(self.zone, x, y));
            },
            "r" => if let (Some(x), Some(y)) = (nombre(&e["x"]), nombre(&e["y"])) {
                let (x, y) = (self.entier(0, x, 4000.), self.entier(1, y, 4000.));
                if (x, y) != (0, 0) {
                    clavier::fais(Geste::Bouge(x, y));
                }
            },
            "w" => if let Some(y) = nombre(&e["y"]) {
                let y = self.entier(2, y, 1200.);
                if y != 0 {
                    clavier::fais(Geste::Molette(y));
                }
            },
            "b" => if let (Some(b), Some(bas)) = (e["b"].as_u64().filter(|b| *b < 5), bas) {
                bascule(&mut self.boutons, b as u8, bas, Geste::Bouton);
            },
            "k" => if let (Some(s), Some(bas)) = (e["c"].as_str().and_then(clavier::scancode), bas) {
                bascule(&mut self.touches, s, bas, Geste::Touche);
            },
            _ => {}
        }
    }

    /// La partie entière, en gardant la virgule pour la prochaine fois.
    fn entier(&mut self, i: usize, v: f64, max: f64) -> i32 {
        let v = v.clamp(-max, max) + self.reste[i];
        self.reste[i] = v.fract();
        v.trunc() as i32
    }

    /// Autorise ou coupe le clavier et la souris. Relâche tout à chaque changement.
    pub fn clavier(&mut self, autorise: bool) {
        self.relache();
        self.autorise = autorise;
    }

    pub fn zone(&mut self, z: Zone) {
        self.zone = Some(z);
    }

    /// Relâche les touches et les boutons de souris tenus. La manette, elle, garde son état :
    /// l'invité ne le renvoie que quand il change.
    pub fn relache(&mut self) {
        for s in std::mem::take(&mut self.touches) {
            clavier::fais(Geste::Touche(s, false));
        }
        for b in std::mem::take(&mut self.boutons) {
            clavier::fais(Geste::Bouton(b, false));
        }
        self.reste = [0.; 3];
    }

    /// Prévenu quand le jeu fait vibrer la manette : force du gros moteur et du petit, de 0 à 255, à chaque changement.
    /// Appelé depuis le thread de la manette : il ne faut pas y traîner.
    pub fn vibrations(&mut self, sortie: impl Fn(u8, u8) + Send + Sync + 'static) {
        self.manette.vibreur(Arc::new(sortie));
    }
}

impl Drop for Commandes {
    fn drop(&mut self) {
        if !self.touches.is_empty() || !self.boutons.is_empty() {
            self.relache();
            clavier::attends_fini(Duration::from_millis(200)); // une touche resterait coincée si l'appli se ferme là
        }
    }
}

/// Un invité ne relâche que ce qu'il tient lui-même : pas les touches que l'hôte est en train d'utiliser.
fn bascule<T: Ord + Copy>(tenus: &mut BTreeSet<T>, quoi: T, bas: bool, geste: fn(T, bool) -> Geste) {
    if bas {
        if clavier::fais(geste(quoi, true)) {
            tenus.insert(quoi);
        }
    } else if tenus.remove(&quoi) {
        clavier::fais(geste(quoi, false));
    }
}

fn nombre(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}
