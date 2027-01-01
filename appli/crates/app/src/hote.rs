//! Cote hote : l'ecran est encode une fois par qualite, puis envoye a ceux qui la demandent.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::{BufMut, Bytes, BytesMut};
use canape_audio::{Choix, Son};
use canape_input::{Commandes, Zone};
use canape_net::{DeInvite, Hote};
use canape_video::{Capture, Cle, Codec, Ecran, Reglage, Source};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::carnet::{Fiche, ajoute, propre};
use crate::bilan::{self, Bilan};
use crate::maj;
use crate::regles::{self, Regles};
use crate::web::{PREMIER, Reseau, Web};
use crate::ligne::{CRANS, DEMI, Ligne, equilibre, ideal};
use crate::serveur::{Ctx, Sortie, Ui, genre};
use crate::sys::{self, Eveil};

const PLACES: [u8; 4] = [1, 3, 0, 4]; // la 2 (milieu) = le pc du jeu

fn codec(n: u64) -> Option<Codec> {
    [Codec::H264, Codec::Hevc, Codec::Av1].into_iter().find(|c| *c as u64 == n)
}

/// Debit d'une qualite, sans depasser ce que supporte le plus lent de ceux qui la regardent.
/// `marge` : voir Ligne::marge.
fn debit(cle: Cle, fps: u32, permis: f64, marge: f64) -> u32 {
    let cadence = if fps > 30 && !cle.demi { 1.0 } else { DEMI };
    (ideal(cle.hauteur, cle.codec) * cadence * marge).min(permis) as u32
}

/// Qui regarde quoi. Lu par le thread de capture a chaque image, pour envoyer sans detour.
#[derive(Default)]
struct Regie(HashMap<u32, Abonne>);
struct Abonne {
    cle: Cle,
    attend_cle: bool,
    images: u32,
}

struct Joueur {
    nom: String,
    /// son identite, vide si son Canape est trop vieux pour qu'on puisse l'enregistrer
    qui: String,
    place: u8,
    res: u32,
    /// il ne veut que 30 images/s (petit PC)
    demi: bool,
    codecs: Vec<Codec>,
    ligne: Ligne,
    /// sa connexion est bien plus lente que celle des autres dans la meme qualite : il a son propre encodage
    lent: bool,
    depuis: Instant,
    /// debit demande pour lui en ce moment
    envoi: u32,
    cmd: Commandes,
    manette: bool,
    /// ce que son appli montre : quand, images/s, ms de decodage
    chez_lui: Option<(Instant, f64, f64)>,
    vu: Instant,
    /// derniere fois qu'il a touche a quelque chose
    actif: Instant,
}

enum Interne {
    Video(canape_video::Evenement),
    Son(u32, canape_audio::Evenement),
    SonPret(u32, anyhow::Result<Son>),
    Apps(Value),
    Web(anyhow::Result<String>),
    WebCoupe,
}

struct Salon {
    net: Reseau,
    out: Sortie,
    joueurs: HashMap<u32, Joueur>,
    regie: Arc<Mutex<Regie>>,
    capture: Option<Capture>,
    ecran: Option<Ecran>,
    son: Option<Son>,
    son_n: u32,
    fps: u32,
    max: u32,
    codecs: Vec<Codec>,
    mire: bool,
    tx: mpsc::UnboundedSender<Interne>,
    ctx: Arc<Ctx>,
    /// comment les potes appellent ce canape
    nom: String,
    regles: Regles,
    /// l'adresse de la page web, quand elle est ouverte
    lien_web: Option<String>,
    bilan: Bilan,
}

fn entete_video(i: &canape_video::Image) -> Bytes {
    let mut b = BytesMut::with_capacity(24 + i.data.len());
    b.put_u8(1);
    b.put_u8(i.image_cle as u8);
    b.put_u8(i.cle.codec as u8);
    b.put_u8(0);
    b.put_u16_le(i.w);
    b.put_u16_le(i.h);
    b.put_u32_le(i.seq);
    b.put_u32_le(i.flux);
    b.put_u64_le(i.pts_us);
    b.put_slice(&i.data);
    b.freeze()
}

fn codec_de(id: u32, j: &Joueur, ici: &[Codec], r: &Regles) -> Codec {
    // (les navigateurs ne lisent pas tous le HEVC et l'AV1 en WebRTC)
    let simple = r.h264 || id >= PREMIER;
    j.codecs.iter().copied().find(|c| !simple && ici.contains(c)).unwrap_or(Codec::H264)
}

fn pseudo(nom: &str, joueurs: &HashMap<u32, Joueur>, id: u32) -> String {
    let nom: String = nom.chars().filter(|c| !c.is_control()).take(20).collect();
    let base = if nom.trim().is_empty() { format!("Joueur {id}") } else { nom.trim().to_string() };
    let pris = |n: &str| joueurs.values().any(|j| j.nom.to_lowercase() == n.to_lowercase());
    let mut nom = base.clone();
    let mut i = 2;
    while pris(&nom) {
        nom = format!("{base} {i}");
        i += 1;
    }
    nom
}

fn liste_amis(l: &[Fiche]) -> Value {
    l.iter().rev().map(|f| json!({"qui": f.qui, "nom": f.nom})).collect()
}

fn liste_apps(l: &[canape_audio::App]) -> Value {
    l.iter().map(|a| json!({"pid": a.pid, "nom": a.nom})).collect()
}

impl Salon {
    fn want(j: &Joueur) -> Value {
        json!({"res": j.res, "fps": if j.demi { 30 } else { 60 }})
    }

    fn cle(&self, id: u32, j: &Joueur) -> Cle {
        let (h, demi) = CRANS[j.ligne.cran];
        let codec = codec_de(id, j, &self.codecs, &self.regles);
        Cle { hauteur: j.res.min(self.max).min(h), codec, demi: self.fps > 30 && (demi || j.demi), lent: j.lent }
    }

    /// Combien ne sont pas sur notre reseau.
    fn loin(&self) -> usize {
        self.joueurs.values().filter(|j| !j.ligne.proche).count()
    }

    /// Ceux qui regardent la meme qualite partagent un encodage, regle sur le plus lent. Si l'ecart est gros, on en fait deux :
    /// une petite connexion n'abime pas l'image des autres.
    fn separe(&mut self, loin: usize) {
        let l: Vec<(u32, Cle, f64)> = self.joueurs.iter().map(|(id, j)| {
            let cle = Cle { lent: false, ..self.cle(*id, j) };
            (*id, cle, debit(cle, self.fps, j.ligne.permis, j.ligne.marge(loin)) as f64)
        }).collect();
        for (id, cle, d) in &l {
            let mieux = l.iter().filter(|x| x.1 == *cle).map(|x| x.2).fold(0.0, f64::max);
            if let Some(j) = self.joueurs.get_mut(id) { j.lent = *d < mieux * if j.lent { 0.92 } else { 0.8 } }
        }
    }

    /// Recalcule qui recoit quoi, et ce que la carte graphique doit encoder.
    fn repartit(&mut self) {
        if self.capture.is_none() { return }
        let loin = self.loin();
        self.separe(loin);
        let Some(cap) = &self.capture else { return };
        let voulu: HashMap<u32, Cle> = self.joueurs.iter().map(|(id, j)| (*id, self.cle(*id, j))).collect();
        let mut reglages: Vec<Reglage> = Vec::new();
        for cle in voulu.values() {
            if !reglages.iter().any(|r| r.cle == *cle) {
                let l = || voulu.iter().filter(|(_, c)| *c == cle).map(|(id, _)| &self.joueurs[id].ligne);
                let permis = l().map(|l| l.permis).fold(f64::MAX, f64::min);
                reglages.push(Reglage { cle: *cle, debit: debit(*cle, self.fps, permis, l().map(|l| l.marge(loin)).fold(2.0, f64::min)) });
            }
        }
        for (id, cle) in &voulu {
            let d = reglages.iter().find(|r| r.cle == *cle).map_or(0, |r| r.debit);
            if let Some(j) = self.joueurs.get_mut(id) {
                j.envoi = d;
                j.ligne.ample = d as f64 > debit(*cle, self.fps, f64::MAX, 1.0) as f64 * 1.05;
            }
            self.net.envoi(*id, d);
        }
        cap.flux(&reglages);
        let mut demandes = Vec::new();
        {
            let mut r = self.regie.lock().unwrap_or_else(|e| e.into_inner());
            r.0.retain(|id, _| voulu.contains_key(id));
            for (id, cle) in voulu {
                if r.0.get(&id).is_none_or(|a| a.cle != cle) {
                    r.0.insert(id, Abonne { cle, attend_cle: true, images: 0 });
                    demandes.push(cle);
                }
            }
        }
        for cle in demandes {
            cap.image_cle(cle);
        }
    }

    fn places(&self) {
        let mut l: Vec<_> = self.joueurs.iter().collect();
        l.sort_by_key(|(id, _)| **id);
        let l: Vec<Value> = l.iter().map(|(id, j)| json!({"id": id, "nom": j.nom, "place": j.place})).collect();
        for id in self.joueurs.keys() {
            self.net.json(*id, &json!({"type": "roster", "you": id, "list": l}));
        }
    }

    fn partage(&mut self, id: Option<&str>) {
        self.coupe_ecran(None);
        let essai = (|| {
            let (source, ecran) = if self.mire {
                (Source::Mire { w: 2560, h: 1440 }, Ecran { id: String::new(), nom: "Mire".into(), x: 0, y: 0, w: 2560, h: 1440, principal: true })
            } else {
                let mut l = canape_video::ecrans()?;
                let n = l.iter().position(|e| id.map_or(e.principal, |i| e.id == i)).or(if l.is_empty() { None } else { Some(0) });
                let e = l.swap_remove(n.ok_or_else(|| anyhow::anyhow!("aucun écran trouvé"))?);
                (Source::Ecran(e.id.clone()), e)
            };
            let (tx, net, regie) = (self.tx.clone(), self.net.clone(), self.regie.clone());
            let cap = Capture::demarre(source, self.fps, move |e| match e {
                canape_video::Evenement::Image(i) => {
                    let mut morceau: Option<Bytes> = None;
                    let mut r = regie.lock().unwrap_or_else(|e| e.into_inner());
                    for (id, a) in r.0.iter_mut().filter(|(_, a)| a.cle == i.cle) {
                        if a.attend_cle && !i.image_cle {
                            continue;
                        }
                        a.attend_cle = false;
                        a.images += 1;
                        net.video(*id, i.image_cle, morceau.get_or_insert_with(|| entete_video(&i)).clone());
                    }
                }
                e => {
                    let _ = tx.send(Interne::Video(e));
                }
            })?;
            anyhow::Ok((cap, ecran))
        })();
        match essai {
            Ok((cap, e)) => {
                for j in self.joueurs.values_mut() {
                    j.cmd.zone(Zone { x: e.x, y: e.y, w: e.w, h: e.h });
                }
                self.ecran = Some(e);
                self.capture = Some(cap);
                self.repartit();
                for id in self.joueurs.keys() {
                    self.net.json(*id, &json!({"type": "image", "on": true}));
                }
                self.out.json(json!({"type": "ecran", "on": true}));
            }
            Err(e) => self.out.json(json!({"type": "ecran", "on": false, "erreur": format!("Partage impossible : {e}")})),
        }
    }

    fn coupe_ecran(&mut self, erreur: Option<String>) {
        if self.capture.take().is_none() {
            return;
        }
        self.ecran = None;
        self.regie.lock().unwrap_or_else(|e| e.into_inner()).0.clear();
        for (id, j) in self.joueurs.iter_mut() {
            j.cmd.relache();
            self.net.json(*id, &json!({"type": "status", "texte": "L'écran n'est plus partagé."}));
        }
        self.out.json(json!({"type": "ecran", "on": false, "erreur": erreur}));
    }

    fn regle_son(&mut self, v: &Value) {
        self.son = None;
        self.son_n += 1;
        if v["on"] != true {
            return self.out.json(json!({"type": "son", "on": false}));
        }
        let choix = v["source"].as_u64().map_or(Choix::ToutSaufVocal, |p| Choix::App(p as u32));
        // Windows met parfois du temps a repondre : a cote, pour ne pas figer les manettes
        let (tx, n) = (self.tx.clone(), self.son_n);
        tokio::task::spawn_blocking(move || {
            let t = tx.clone();
            let son = Son::demarre(choix, move |e| {
                let _ = t.send(Interne::Son(n, e));
            });
            let _ = tx.send(Interne::SonPret(n, son));
        });
    }

    fn son_pret(&mut self, son: anyhow::Result<Son>) {
        match son {
            Ok(s) => {
                self.out.json(json!({"type": "son", "on": true, "exclu": s.exclu()}));
                self.son = Some(s);
            }
            Err(e) => self.out.json(json!({"type": "son", "on": false, "erreur": format!("Son impossible : {e}")})),
        }
    }

    /// Un jeu lance apres la creation du canape doit apparaitre dans la liste.
    fn cherche_apps(&self) {
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(Interne::Apps(liste_apps(&canape_audio::apps())));
        });
    }

    fn arrive(&mut self, id: u32, nom: &str, qui: String, ami: bool, appli: &str) {
        let libre = PLACES.into_iter().find(|p| self.joueurs.values().all(|j| j.place != *p));
        let Some(place) = libre.filter(|_| self.joueurs.len() < self.regles.places) else {
            return self.net.vire(id, &format!("C'est complet ({} max).", self.regles.places));
        };
        let nom = pseudo(nom, &self.joueurs, id);
        let n = self.joueurs.len() + 1;
        for j in self.joueurs.values_mut() {
            j.ligne.partage(n);
        }
        let mut cmd = Commandes::new();
        let vers = self.net.clone();
        cmd.vibrations(move |fort, faible| vers.json(id, &json!({"type": "vibre", "g": fort, "p": faible})));
        if let Some(e) = &self.ecran {
            cmd.zone(Zone { x: e.x, y: e.y, w: e.w, h: e.h });
        }
        let qui = if appli.is_empty() { String::new() } else { qui };
        let connu = self.ctx.carnet.lit().amis.iter().find(|f| ami && f.qui == qui && f.debit > 0).map(|f| f.debit as f64);
        let j = Joueur {
            nom: nom.clone(), qui: qui.clone(), place, res: 1080, demi: false, codecs: vec![Codec::H264], ligne: Ligne::new(n, connu), lent: false, depuis: Instant::now(), envoi: 0,
            cmd, manette: false, chez_lui: None, vu: Instant::now(), actif: Instant::now(),
        };
        self.out.json(json!({"type": "viewer", "id": id, "nom": nom, "place": place, "want": Self::want(&j),
            "ami": ami, "enregistrable": !qui.is_empty()}));
        self.joueurs.insert(id, j);
        self.net.json(id, &json!({"type": "entre", "nom": nom}));
        let moi = maj::moi();
        self.net.json(id, &json!({"type": "chez", "nom": self.nom, "on": ami, "version": moi.exe.as_ref().map(|_| &moi.version)}));
        if ami && !qui.is_empty() {
            self.retient(&qui, Some(&nom)); // il a peut-etre change de pseudo
        }
        self.net.json(id, &if self.capture.is_some() { json!({"type": "image", "on": true}) }
            else { json!({"type": "status", "texte": "L'écran n'est pas encore partagé. Ça arrive."}) });
        self.places();
        self.partage_debit();
        self.repartit();
    }

    /// Enregistre un pote (avec son nom) ou l'oublie. Lui aussi est prevenu, s'il est la.
    fn retient(&mut self, qui: &str, nom: Option<&str>) {
        self.net.net.ami(qui, nom.is_some());
        let amis = self.ctx.carnet.change(|c| {
            match nom {
                Some(n) => {
                    let debit = c.amis.iter().find(|f| f.qui == qui).map_or(0, |f| f.debit);
                    ajoute(&mut c.amis, Fiche { qui: qui.into(), nom: n.into(), debit, ..Default::default() })
                }
                None => c.amis.retain(|f| f.qui != qui),
            }
            c.amis.clone()
        });
        self.out.json(json!({"type": "amis", "amis": liste_amis(&amis)}));
        for (id, _) in self.joueurs.iter().filter(|(_, j)| j.qui == qui) {
            self.net.json(*id, &json!({"type": "ami", "on": nom.is_some()}));
            self.out.json(json!({"type": "ami", "id": id, "on": nom.is_some()}));
        }
    }

    fn part(&mut self, id: u32) {
        if let Some(j) = self.joueurs.remove(&id) {
            self.note_ligne(&[&j]);
            self.out.json(json!({"type": "viewer-left", "id": id}));
            self.places();
            self.repartit();
        }
    }

    /// Retient ce que tenait la connexion des potes enregistres, pour partir a la bonne qualite la prochaine fois.
    fn note_ligne(&self, l: &[&Joueur]) {
        let l: Vec<_> = l.iter().filter(|j| !j.qui.is_empty() && j.envoi > 0 && j.depuis.elapsed() > Duration::from_secs(45))
            .filter_map(|j| Some((&j.qui, j.ligne.tenu()? as u64))).collect();
        if !l.is_empty() {
            self.ctx.carnet.change(|c| for f in &mut c.amis {
                if let Some((_, d)) = l.iter().find(|(q, _)| **q == f.qui) { f.debit = *d }
            });
        }
    }

    fn commande(&mut self, id: u32, e: &Value) {
        let Some(j) = self.joueurs.get_mut(&id) else { return };
        // sans image, on ne joue pas : rien ne doit bouger sur le PC de l'hote
        if self.capture.is_none() && !matches!(e["t"].as_str(), Some("g" | "gx" | "up")) {
            return;
        }
        j.cmd.traite(e);
        if e["t"] != "up" { j.actif = Instant::now() }
        match e["t"].as_str() {
            Some("g") => {
                j.manette = true;
                if j.vu.elapsed() > Duration::from_millis(140) {
                    j.vu = Instant::now();
                    self.out.json(json!({"type": "manette", "id": id}));
                }
            }
            Some("gx") => j.manette = false,
            _ => {}
        }
    }

    fn message(&mut self, id: u32, v: &Value) {
        match genre(v) {
            "input" => self.commande(id, &v["e"]),
            "want" => {
                let Some(j) = self.joueurs.get_mut(&id) else { return };
                if let Some(r) = v["res"].as_u64().filter(|r| matches!(r, 540 | 720 | 1080 | 1440)) {
                    j.res = r as u32;
                }
                j.demi = v["fps"] == 30;
                if let Some(l) = v["codecs"].as_array() {
                    j.codecs = l.iter().take(8).filter_map(|c| codec(c.as_u64()?)).collect();
                }
                self.repartit();
            }
            "stats" => if let Some(j) = self.joueurs.get_mut(&id) {
                j.chez_lui = v["fps"].as_f64().zip(v["decode_ms"].as_f64()).map(|(f, d)| (Instant::now(), f, d));
            },
            _ => {}
        }
    }

    /// La limite que l'hote a fixee, a partager entre ceux qui sont loin.
    fn partage_debit(&mut self) {
        let loin = self.loin();
        let max = if self.regles.debit == 0 { f64::MAX } else {
            let besoins = self.joueurs.iter().filter(|(_, j)| !j.ligne.proche).map(|(id, j)| {
                let codec = codec_de(*id, j, &self.codecs, &self.regles);
                debit(Cle { hauteur: j.res.min(self.max), codec, demi: j.demi, lent: false }, self.fps, f64::MAX, j.ligne.marge(loin)) as f64
            }).collect();
            regles::part(self.regles.debit as f64 * 1e6, besoins)
        };
        for j in self.joueurs.values_mut() {
            j.ligne.max = max;
        }
    }

    fn regle(&mut self, r: Regles) {
        self.regles = r;
        canape_audio::debit(r.son as i32 * 1000);
        canape_input::playstation(r.ps4);
        self.net.net.amis_seuls(r.amis_seuls);
        self.partage_debit();
        self.repartit();
    }

    fn vire_inactifs(&self) {
        let max = Duration::from_secs(self.regles.inactif * 60);
        for (id, _) in self.joueurs.iter().filter(|(_, j)| !max.is_zero() && j.actif.elapsed() > max) {
            self.net.vire(*id, &format!("Retiré du canapé : rien touché depuis {} minutes.", self.regles.inactif));
        }
    }

    /// Le lien pour ceux qui n'ont pas l'appli. Cloudflare met quelques secondes a repondre.
    fn ouvre_web(&mut self) {
        if let Some(l) = &self.lien_web {
            return self.web_pret(&l.clone());
        }
        self.out.json(json!({"type": "web", "etat": "cours"}));
        let (web, tx) = (self.net.web.clone(), self.tx.clone());
        tokio::spawn(async move {
            let coupe = tx.clone();
            let l = web.ouvre(move || { let _ = coupe.send(Interne::WebCoupe); }).await;
            let _ = tx.send(Interne::Web(l));
        });
    }

    fn web_pret(&mut self, l: &str) {
        self.lien_web = Some(l.into());
        let lien = format!("{l}#{}", self.net.net.code());
        let copie = !self.ctx.options.local && sys::copie(&format!("Viens jouer sur mon Canapé : {lien}"));
        self.out.json(json!({"type": "web", "etat": "pret", "lien": lien, "copie": copie}));
    }

    fn evenement(&mut self, e: DeInvite) {
        match e {
            DeInvite::Arrive { id, nom, qui, ami, appli } => self.arrive(id, &nom, qui, ami, &appli),
            DeInvite::Json { id, v } => self.message(id, &v),
            DeInvite::Manette { id, v } => self.commande(id, &v),
            DeInvite::ImageCle { id } => {
                let cle = self.regie.lock().unwrap_or_else(|e| e.into_inner()).0.get(&id).map(|a| a.cle);
                if let (Some(cle), Some(cap)) = (cle, &self.capture) { cap.image_cle(cle) }
            }
            DeInvite::Parti { id } => self.part(id),
        }
    }

    /// Une fois par seconde : l'etat de chacun, et la qualite qui s'adapte a sa connexion.
    fn seconde(&mut self) {
        self.vire_inactifs();
        self.partage_debit();
        let mut change = false;
        let mut infos = Vec::new();
        for (id, j) in self.joueurs.iter_mut() {
            let Some(l) = self.net.lien(*id) else { continue };
            if self.capture.is_some() {
                let codec = codec_de(*id, j, &self.codecs, &self.regles);
                change |= j.ligne.seconde(&l, codec, j.envoi as f64);
            }
            infos.push((*id, l));
        }
        if self.capture.is_some() {
            let (max, fps, codecs, regles) = (self.max, self.fps, &self.codecs, &self.regles);
            let mut lignes: Vec<_> = self.joueurs.iter_mut().map(|(id, j)| {
                let codec = codec_de(*id, j, codecs, regles);
                let cle = Cle { hauteur: j.res.min(max), codec, demi: j.demi, lent: false };
                (&mut j.ligne, debit(cle, fps, f64::MAX, 1.0) as f64)
            }).collect();
            change |= equilibre(&mut lignes);
        }
        if change {
            self.repartit();
        }
        let mut note = Vec::new();
        for (id, l) in infos {
            let Some(j) = self.joueurs.get(&id) else { continue };
            let (cle, images) = match self.regie.lock().unwrap_or_else(|e| e.into_inner()).0.get_mut(&id) {
                Some(a) => (Some(a.cle), std::mem::take(&mut a.images)),
                None => (None, 0),
            };
            if let Some(c) = cle.filter(|_| images > 0) {
                note.push(bilan::Seconde {
                    nom: j.nom.clone(), hauteur: c.hauteur, images, sature: l.sature, direct: l.direct, proche: j.ligne.proche, chez_lui: bilan::frais(&j.chez_lui),
                });
            }
            self.out.json(json!({"type": "viewer-info", "id": id, "h": cle.map(|c| c.hauteur), "fps": images, "mbps": l.mbps, "rtt": l.rtt_ms.round(),
                "direct": l.direct, "codec": cle.map(|c| c.codec as u8), "sature": l.sature || CRANS[j.ligne.cran].0 < j.res.min(self.max), "manette": j.manette}));
        }
        self.bilan.note(&note);
    }
}

/// None = la fenetre est fermee, Some = retour a l'accueil.
pub async fn session(ui: &mut Ui, demande: &Value) -> Option<()> {
    let o = &ui.ctx.options;
    // ces listes interrogent Windows : pas sur le fil principal, et en meme temps que le reseau demarre
    let listes = tokio::task::spawn_blocking(|| {
        (canape_video::ecrans().unwrap_or_default(), canape_video::codecs(), canape_audio::apps(), canape_input::manettes())
    });
    let carnet = ui.ctx.carnet.lit();
    let reseau = Hote::demarre(canape_net::Reglages {
        max_invites: 4,
        local_seulement: o.local,
        cle: Some(carnet.hote),
        amis: carnet.amis.iter().map(|f| f.qui.clone()).collect(),
    });
    let (reseau, listes) = tokio::join!(reseau, listes);
    let (ecrans, codecs, apps, manettes) = listes.unwrap_or_else(|_| (Vec::new(), vec![Codec::H264], Vec::new(), Err("Manettes indisponibles.".into())));
    let (net, mut rx) = match reseau {
        Ok(x) => x,
        Err(e) => {
            ui.out.json(json!({"type": "erreur", "texte": format!("Impossible de créer le canapé : {e}")}));
            return Some(());
        }
    };
    if let Some(exe) = &maj::moi().exe { net.propose(exe.clone()) }
    let mut apps = liste_apps(&apps);
    let mut n = 0u32;
    let (tx, mut interne) = mpsc::unbounded_channel();
    ui.out.json(json!({
        "amis": liste_amis(&carnet.amis),
        "regles": Regles::lit(&carnet.regles).json(),
        "type": "hote", "code": net.code(), "invitation": net.invitation(),
        "ecrans": ecrans.iter().map(|e| json!({"id": e.id, "nom": e.nom, "w": e.w, "h": e.h, "principal": e.principal})).collect::<Vec<_>>(),
        "apps": apps,
        "manettes": manettes.map_or_else(Value::from, |_| Value::from(true)),
        "codecs": codecs.iter().map(|c| *c as u8).collect::<Vec<_>>(),
    }));
    let (web, mut rx_web) = Web::new(net.clone(), o.local);
    let mut s = Salon {
        net: Reseau { net: net.clone(), web: web.clone() }, out: ui.out.clone(), joueurs: HashMap::new(), regie: Default::default(), capture: None, ecran: None,
        son: None, son_n: 0, fps: 60, max: 1440, codecs, mire: o.mire, tx, ctx: ui.ctx.clone(),
        nom: Some(propre(demande["nom"].as_str().unwrap_or(""))).filter(|n| !n.is_empty()).unwrap_or("ton pote".into()),
        regles: Regles::lit(&carnet.regles), lien_web: None, bilan: Bilan::default(),
    };
    s.regle(s.regles);
    let _eveil = Eveil::new();
    let mut tic = tokio::time::interval(Duration::from_secs(1));
    tic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let fin = loop {
        tokio::select! {
            m = rx.recv() => match m {
                Some(e) => s.evenement(e),
                None => {
                    ui.out.json(json!({"type": "erreur", "texte": "Le réseau s'est arrêté. Recrée le canapé."}));
                    break Some(());
                }
            },
            Some(e) = rx_web.recv() => s.evenement(e),
            Some(e) = interne.recv() => match e {
                Interne::Video(canape_video::Evenement::Apercu { w, h, rgba }) => {
                    let mut b = BytesMut::with_capacity(8 + rgba.len());
                    b.put_u32_le(3);
                    b.put_u16_le(w);
                    b.put_u16_le(h);
                    b.put_slice(&rgba);
                    s.out.leger(b.freeze());
                }
                Interne::Video(canape_video::Evenement::Arret(t)) => s.coupe_ecran(Some(t)),
                Interne::Video(_) => {}
                Interne::Web(Ok(l)) => s.web_pret(&l),
                Interne::Web(Err(e)) => {
                    s.net.web.ferme_lien();
                    s.out.json(json!({"type": "web", "etat": "non", "texte": format!("{e:#}")}));
                }
                Interne::WebCoupe => if s.lien_web.take().is_some() {
                    s.net.web.ferme_lien();
                    s.out.json(json!({"type": "web", "etat": "non", "texte": "Le lien web s'est coupé. Refais-en un pour les prochains."}));
                },
                Interne::Son(n, _) | Interne::SonPret(n, _) if n != s.son_n => {} // vient du son d'avant
                Interne::SonPret(_, son) => s.son_pret(son),
                Interne::Apps(l) => if l != apps {
                    apps = l;
                    s.out.json(json!({"type": "apps", "apps": apps}));
                },
                Interne::Son(_, canape_audio::Evenement::Paquet(p)) => {
                    let mut b = BytesMut::with_capacity(16 + p.opus.len());
                    b.put_u32_le(2);
                    b.put_u32_le(p.seq);
                    b.put_u64_le(p.pts_us);
                    b.put_slice(&p.opus);
                    let b = b.freeze();
                    for id in s.joueurs.keys() { s.net.son(*id, b.clone()) }
                }
                Interne::Son(_, canape_audio::Evenement::Niveau(x)) =>
                    s.out.json(json!({"type": "son", "on": true, "exclu": s.son.as_ref().and_then(|s| s.exclu()), "niveau": x})),
                Interne::Son(_, canape_audio::Evenement::Arret(t)) => {
                    s.son = None;
                    s.out.json(json!({"type": "son", "on": false, "erreur": t}));
                }
            },
            _ = tic.tick() => {
                s.seconde();
                n += 1;
                if n.is_multiple_of(4) { s.cherche_apps() }
            }
            v = ui.recoit() => {
                let Some(v) = v else { break None };
                if ui.commun(&v) { continue }
                match genre(&v) {
                    "ecran" => if v["on"] == true { s.partage(v["id"].as_str()) } else { s.coupe_ecran(None) },
                    "fps" => {
                        s.fps = if v["v"] == 30 { 30 } else { 60 };
                        if let Some(c) = &s.capture { c.fps(s.fps) }
                        s.repartit();
                    }
                    "max" => if let Some(r) = v["res"].as_u64().filter(|r| matches!(r, 720 | 1080 | 1440)) {
                        s.max = r as u32;
                        s.repartit();
                    },
                    "son" => s.regle_son(&v),
                    "kbm" => if let Some(id) = v["id"].as_u64().map(|i| i as u32) && let Some(j) = s.joueurs.get_mut(&id) {
                        let on = v["on"] == true;
                        j.cmd.clavier(on);
                        s.net.json(id, &json!({"type": "kbm", "on": on}));
                    },
                    "ami" => if let Some(j) = v["id"].as_u64().and_then(|i| s.joueurs.get(&(i as u32))).filter(|j| !j.qui.is_empty()) {
                        let (qui, nom) = (j.qui.clone(), j.nom.clone());
                        s.retient(&qui, (v["on"] == true).then_some(&nom));
                    },
                    "oublie" => if let Some(qui) = v["qui"].as_str() { s.retient(qui, None) },
                    "virer" => if let Some(id) = v["id"].as_u64().map(|i| i as u32) {
                        // sinon il reviendrait tout de suite, sans code
                        if let Some(qui) = s.joueurs.get(&id).map(|j| j.qui.clone()).filter(|q| !q.is_empty()) { s.retient(&qui, None) }
                        s.net.vire(id, "L'hôte t'a retiré du canapé.")
                    },
                    "copier" => if sys::copie(&format!("Viens jouer sur mon Canapé : {}", s.net.net.invitation())) {
                        s.out.json(json!({"type": "copie"}));
                    },
                    "web" => if v["on"] == true { s.ouvre_web() } else {
                        s.lien_web = None;
                        s.net.web.ferme_lien();
                        s.out.json(json!({"type": "web", "etat": "non"}));
                    },
                    "regles" => {
                        let r = Regles::lit(&v["v"]);
                        ui.ctx.carnet.change(|c| c.regles = r.json());
                        s.regle(r);
                    }
                    "quitter" => break Some(()),
                    _ => {}
                }
            }
        }
    };
    s.son = None;
    s.capture = None;
    s.note_ligne(&s.joueurs.values().collect::<Vec<_>>());
    if let Some(b) = s.bilan.json() {
        *ui.ctx.bilan.lock().unwrap_or_else(|e| e.into_inner()) = s.bilan.texte();
        s.out.json(b);
    }
    s.joueurs.clear(); // tout est relache, les manettes se debranchent
    web.ferme();
    net.ferme().await;
    fin
}
