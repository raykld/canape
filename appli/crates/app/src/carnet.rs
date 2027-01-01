//! Ce que Canape retient d'une fois sur l'autre, dans %LOCALAPPDATA%\Canape\carnet.json : nos identites (secretes),
//! les potes qui entrent sans code chez nous, et les canapes ou on entre sans code.
use std::path::PathBuf;

use serde_json::{Value, json};

#[derive(Clone, Default)]
pub struct Carnet {
    /// Une identite pour recevoir, une autre pour aller chez les autres : on peut faire les deux sur le meme PC.
    pub hote: [u8; 32],
    pub invite: [u8; 32],
    pub amis: Vec<Fiche>,
    pub canapes: Vec<Fiche>,
    /// La derniere invitation utilisee, pour la remettre apres une mise a jour.
    pub derniere: String,
    pub pseudo: String,
    /// voir regles.rs
    pub regles: Value,
}

#[derive(Clone, PartialEq, Default)]
pub struct Fiche {
    /// Son identite.
    pub qui: String,
    pub nom: String,
    /// Pour un canape : l'invitation, code perime compris.
    pub invitation: String,
    /// Pour un pote : ce que sa connexion tenait la derniere fois, en bit/s (0 : on ne sait pas).
    pub debit: u64,
}

const FICHES_MAX: usize = 50;

pub fn ajoute(l: &mut Vec<Fiche>, f: Fiche) {
    l.retain(|x| x.qui != f.qui);
    l.push(f);
    if l.len() > FICHES_MAX {
        l.remove(0);
    }
}

/// Un nom venu du reseau : court, et sans rien d'invisible.
pub fn propre(nom: &str) -> String {
    nom.chars().filter(|c| c.is_alphanumeric() || c.is_ascii_punctuation() || *c == ' ').take(20).collect::<String>().trim().to_string()
}

pub struct Classeur {
    fichier: Option<PathBuf>, // None : rien n'est garde (tests)
    c: std::sync::Mutex<Carnet>,
}

impl Classeur {
    pub fn ouvre(jetable: bool) -> Self {
        let dossier = std::env::var_os("CANAPE_DOSSIER").map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").filter(|_| !jetable).map(|d| PathBuf::from(d).join("Canape")));
        let neuf = Carnet { hote: rand::random(), invite: rand::random(), ..Default::default() };
        let c = Classeur { fichier: dossier.map(|d| d.join("carnet.json")), c: std::sync::Mutex::new(neuf) };
        c.change(|_| ()); // les identites existent sur le disque des le premier lancement
        c
    }

    pub fn lit(&self) -> Carnet {
        self.c.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// On relit le fichier avant de le changer : un autre Canape ouvert a pu y ecrire.
    pub fn change<T>(&self, f: impl FnOnce(&mut Carnet) -> T) -> T {
        let mut c = self.c.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = self.fichier.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| decode(&b)) {
            *c = l;
        }
        let r = f(&mut c);
        if let Some(f) = &self.fichier {
            let _ = f.parent().map(std::fs::create_dir_all);
            // a cote puis a la place : une coupure de courant ne laisse jamais un carnet a moitie ecrit
            let tmp = f.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, encode(&c).to_string()).is_ok() && std::fs::rename(&tmp, f).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        r
    }
}

fn hexa(b: &[u8; 32]) -> String {
    b.iter().map(|o| format!("{o:02x}")).collect()
}

fn encode(c: &Carnet) -> Value {
    let fiches = |l: &[Fiche]| l.iter().map(|f| json!({"qui": f.qui, "nom": f.nom, "invitation": f.invitation, "debit": f.debit})).collect::<Value>();
    json!({"hote": hexa(&c.hote), "invite": hexa(&c.invite), "amis": fiches(&c.amis), "canapes": fiches(&c.canapes), "derniere": c.derniere, "pseudo": c.pseudo, "regles": c.regles})
}

fn decode(b: &[u8]) -> Option<Carnet> {
    let v: Value = serde_json::from_slice(b).ok()?;
    let cle = |n: &str| -> Option<[u8; 32]> {
        let t = v[n].as_str().filter(|t| t.len() == 64 && t.is_ascii())?;
        let mut c = [0; 32];
        for (i, o) in c.iter_mut().enumerate() {
            *o = u8::from_str_radix(&t[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(c)
    };
    let texte = |v: &Value| v.as_str().unwrap_or("").to_string();
    let fiches = |n: &str| v[n].as_array().into_iter().flatten().take(FICHES_MAX)
        .map(|f| Fiche { qui: texte(&f["qui"]), nom: texte(&f["nom"]), invitation: texte(&f["invitation"]), debit: f["debit"].as_u64().unwrap_or(0) }).filter(|f| !f.qui.is_empty()).collect();
    Some(Carnet { hote: cle("hote")?, invite: cle("invite")?, amis: fiches("amis"), canapes: fiches("canapes"), derniere: texte(&v["derniere"]), pseudo: texte(&v["pseudo"]), regles: v["regles"].clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_retour() {
        let mut c = Carnet { hote: [0xab; 32], invite: [3; 32], derniere: "X".into(), ..Default::default() };
        for i in 0..60 {
            ajoute(&mut c.amis, Fiche { qui: format!("{i}"), nom: "Zoé".into(), ..Default::default() });
        }
        ajoute(&mut c.amis, Fiche { qui: "59".into(), nom: "Zoé 2".into(), debit: 7_000_000, ..Default::default() });
        let d = decode(encode(&c).to_string().as_bytes()).unwrap();
        assert!(d.hote == c.hote && d.invite == c.invite && d.amis == c.amis && d.derniere == "X");
        assert!(d.amis.len() == 50 && d.amis[49].nom == "Zoé 2");
        assert!(decode(b"{}").is_none() && decode(b"n'importe quoi").is_none());
        assert_eq!(propre("  Zo\u{202e}é\n <b> "), "Zoé <b>");
    }
}
