//! Banc d'essai du réseau, tout sur ce PC : `cargo run --release -p canape-net --example banc -- <essai> [secondes] [tempsreel|bbr3|cubic]`
//!
//! - `local`    : 4 invités, 20 Mb/s chacun + son + manettes
//! - `bride`    : pareil, mais l'invité 1 est derrière une mauvaise connexion (délai, gigue, pertes, débit)
//! - `lignes`   : un seul invité, plusieurs sortes de lignes, pour comparer les réglages (`lignes 12 2` : la 3e seulement)
//! - `coupures` : départ brutal, coupure de quelques secondes, départ propre, hôte qui ferme

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use canape_net::{Banc, Controleur, DeHote, DeInvite, Hote, Invite, Lien, Reglages};
use rand::RngExt;
use relais::{PARFAIT, Regle, Relais};
use serde_json::json;
use tokio::sync::mpsc::Receiver;
use tokio::time::sleep;

mod relais;

fn us() -> u64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_micros() as u64
}

fn stats(v: &mut [f32]) -> String {
    if v.is_empty() {
        return "rien".into();
    }
    v.sort_by(f32::total_cmp);
    let p = |q: f32| v[((v.len() - 1) as f32 * q) as usize];
    format!("moy {:.1} / médiane {:.1} / p99 {:.1} / max {:.1} ms", v.iter().sum::<f32>() / v.len() as f32, p(0.5), p(0.99), p(1.))
}

#[derive(Default)]
struct Bilan {
    images: Vec<f32>,
    /// La première seconde est comptée à part : c'est là que le débit se cherche.
    debut: Option<Instant>,
    lentes_au_debut: u32,
    cles: u32,
    desordre: u32,
    trous: u32, // plus de 100 ms sans image
    pire_trou: f32,
    son: Vec<f32>,
    son_desordre: u32,
    derniere: Option<(u32, u32, Instant)>,
    dernier_son: Option<u32>,
    fin: Option<String>,
}

/// Ce que l'invité reçoit, vérifié image par image.
async fn invite_lit(mut rx: Receiver<DeHote>, b: Arc<Mutex<Bilan>>) {
    while let Some(e) = rx.recv().await {
        let mut b = b.lock().unwrap();
        let u32_a = |d: &Bytes, i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
        let pts = |d: &Bytes, i: usize| us().saturating_sub(u64::from_le_bytes(d[i..i + 8].try_into().unwrap())) as f32 / 1000.;
        match e {
            DeHote::Video(d) => {
                let (cle, seq, flux, t) = (d[1] & 1 != 0, u32_a(&d, 8), u32_a(&d, 12), Instant::now());
                if d[24..].iter().any(|&o| o != seq as u8) {
                    b.desordre += 1000; // contenu abîmé
                }
                if let Some((f, s, quand)) = b.derniere {
                    let trou = quand.elapsed().as_secs_f32() * 1000.;
                    b.trous += (trou > 100.) as u32;
                    b.pire_trou = b.pire_trou.max(trou);
                    let recule = f == flux && seq <= s;
                    b.desordre += (recule || (!cle && (f, s + 1) != (flux, seq))) as u32;
                } else {
                    b.desordre += !cle as u32;
                }
                b.cles += cle as u32;
                b.derniere = Some((flux, seq, t));
                let l = pts(&d, 16);
                if b.debut.get_or_insert(t).elapsed() < Duration::from_secs(1) {
                    b.lentes_au_debut += (l > 100.) as u32;
                }
                b.images.push(l);
            }
            DeHote::Son(d) => {
                let seq = u32_a(&d, 4);
                b.son_desordre += b.dernier_son.is_some_and(|s| seq <= s) as u32;
                b.dernier_son = Some(seq);
                b.son.push(pts(&d, 8));
            }
            DeHote::Refuse(t) | DeHote::Coupe(t) => b.fin = Some(t),
            DeHote::Entre | DeHote::Json(_) => {}
        }
    }
}

/// Un faux encodeur : une image toutes les 1/60 s, des images clés 5 fois plus grosses à la demande.
struct Encodeur {
    mbps: AtomicU32,
    flux: AtomicU32,
    cle: AtomicBool,
    clients: Mutex<Vec<u32>>,
    envoyees: AtomicU32,
    pousse_max_us: AtomicU32,
}

impl Encodeur {
    fn new(flux: u32, mbps: u32) -> Arc<Self> {
        Arc::new(Encodeur { mbps: mbps.into(), flux: flux.into(), cle: true.into(), clients: Default::default(), envoyees: 0.into(), pousse_max_us: 0.into() })
    }

    fn lance(self: &Arc<Self>, h: Hote, fini: Arc<AtomicBool>) {
        let e = self.clone();
        std::thread::spawn(move || {
            let (mut t, mut seq, mut flux, mut derniere_cle) = (Instant::now(), 0u32, 0, Instant::now());
            while !fini.load(Relaxed) {
                t += Duration::from_nanos(16_666_667);
                std::thread::sleep(t.saturating_duration_since(Instant::now()));
                let f = e.flux.load(Relaxed);
                let neuf = f != flux;
                if neuf {
                    (flux, seq) = (f, 0);
                }
                // regroupées, 4 par seconde au plus, comme le vrai
                let cle = neuf || (derniere_cle.elapsed() > Duration::from_millis(250) && e.cle.swap(false, Relaxed));
                if cle {
                    derniere_cle = Instant::now();
                }
                let taille = e.mbps.load(Relaxed) as f32 * 1e6 / 8. / 60. * if cle { 5. } else { rand::rng().random_range(0.75..1.25) };
                let mut b = vec![seq as u8; 24 + taille as usize];
                (b[0], b[1], b[2], b[3]) = (1, cle as u8, 1, 0);
                b[8..12].copy_from_slice(&seq.to_le_bytes());
                b[12..16].copy_from_slice(&flux.to_le_bytes());
                b[16..24].copy_from_slice(&us().to_le_bytes());
                seq += 1;
                let b = Bytes::from(b);
                for id in e.clients.lock().unwrap().iter() {
                    let t = Instant::now();
                    h.video(*id, cle, b.clone());
                    e.pousse_max_us.fetch_max(t.elapsed().as_micros() as u32, Relaxed);
                }
                e.envoyees.fetch_add(1, Relaxed);
            }
        });
    }
}

fn lance_son(h: Hote, ids: Vec<u32>, fini: Arc<AtomicBool>, sons: Arc<AtomicU32>) {
    std::thread::spawn(move || {
        let mut t = Instant::now();
        for seq in 0u32.. {
            if fini.load(Relaxed) {
                return;
            }
            t += Duration::from_millis(10);
            std::thread::sleep(t.saturating_duration_since(Instant::now()));
            let mut b = vec![7; 16 + 200];
            (b[0], b[1], b[2], b[3]) = (2, 0, 0, 0);
            b[4..8].copy_from_slice(&seq.to_le_bytes());
            b[8..16].copy_from_slice(&us().to_le_bytes());
            let b = Bytes::from(b);
            ids.iter().for_each(|id| h.son(*id, b.clone()));
            sons.fetch_add(1, Relaxed);
        }
    });
}

/// Une manette agitée : 125 positions de stick par seconde, et des appuis dont la moitié sont instantanés.
#[derive(Default)]
struct Manette {
    envois: Mutex<HashMap<i64, Instant>>,
    appuis: AtomicU32,
    recus: AtomicU32,
    latences: Mutex<Vec<f32>>,
    enfonce: AtomicBool,
    debranchee: AtomicBool,
    relache_a: Mutex<Option<Instant>>,
    tenue_min_us: AtomicU32,
}

fn lance_manette(i: Invite, m: Arc<Manette>, fini: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        m.tenue_min_us.store(u32::MAX, Relaxed);
        let mut n = 0i64;
        let g = |n: i64, b: u32| json!({"t": "g", "b": b, "l": [0, 0], "a": [n as f64 / 32767., 0, 0, 0]});
        while !fini.load(Relaxed) {
            n += 1;
            m.envois.lock().unwrap().insert(n, Instant::now());
            if n % 25 == 0 {
                m.appuis.fetch_add(1, Relaxed);
                i.manette(&g(n, 1));
                if n % 50 == 0 {
                    std::thread::sleep(Duration::from_millis(60));
                }
                n += 1;
                m.envois.lock().unwrap().insert(n, Instant::now());
            }
            i.manette(&g(n, 0));
            std::thread::sleep(Duration::from_millis(8));
        }
        i.manette(&json!({"t": "gx"}));
    });
}

impl Manette {
    fn recoit(&self, v: &serde_json::Value) {
        if v["t"] == "gx" {
            return self.debranchee.store(true, Relaxed);
        }
        let n = (v["a"][0].as_f64().unwrap() * 32767.).round() as i64;
        if let Some(t) = self.envois.lock().unwrap().remove(&n) {
            self.latences.lock().unwrap().push(t.elapsed().as_secs_f32() * 1000.);
        }
        let b = v["b"] == 1;
        if b != self.enfonce.swap(b, Relaxed) {
            if b {
                self.recus.fetch_add(1, Relaxed);
                *self.relache_a.lock().unwrap() = Some(Instant::now());
            } else if let Some(t) = *self.relache_a.lock().unwrap() {
                self.tenue_min_us.fetch_min(t.elapsed().as_micros() as u32, Relaxed);
            }
        }
    }
}

type Rx = Receiver<DeInvite>;

async fn hote(cc: Controleur) -> (Hote, Rx) {
    let banc = Banc { ecoute: "127.0.0.1".parse().ok(), controle: cc, ..Default::default() };
    Hote::demarre_banc(Reglages { max_invites: 4, local_seulement: true, ..Default::default() }, banc).await.unwrap()
}

fn port(h: &Hote) -> std::net::SocketAddr {
    // le port est dans l'invitation : on le retrouve en la relisant comme un invité
    std::net::SocketAddr::from(([127, 0, 0, 1], h.port()))
}

async fn invite(h: &Hote, rx: &mut Rx, nom: &str, ligne: Option<[Regle; 2]>) -> (u32, Invite, Receiver<DeHote>, Option<Relais>) {
    let relais = ligne.map(|[a, b]| Relais::new(port(h), a, b));
    let ecoute = if relais.is_some() { "::1" } else { "127.0.0.1" }.parse().ok();
    let banc = Banc { ecoute, passe_par: relais.as_ref().map(|r| r.adresse), cle: std::env::var("APPLI").is_ok().then(rand::random), ..Default::default() };
    let (i, recu) = Invite::rejoint_banc(&h.invitation(), nom, true, banc, &std::env::var("APPLI").unwrap_or_default()).await.unwrap();
    let id = loop {
        if let Some(DeInvite::Arrive { id, .. }) = rx.recv().await {
            break id;
        }
    };
    (id, i, recu, relais)
}

fn affiche(l: Option<Lien>) -> String {
    l.map_or("parti".into(), |l| format!("rtt {:5.1} ms, {}, {:5.1} Mb/s, retard {:5.1} ms{}", l.rtt_ms,
        if l.direct { "direct" } else { "relais" }, l.mbps, l.retard_ms, if l.sature { ", SATURÉ" } else { "" }))
}

struct Partie {
    h: Hote,
    ids: Vec<u32>,
    invites: Vec<Invite>,
    bilans: Vec<Arc<Mutex<Bilan>>>,
    manettes: Vec<Arc<Manette>>,
    encodeur: Arc<Encodeur>,
    demandes: Arc<AtomicU32>,
    sons: Arc<AtomicU32>,
    _relais: Vec<Option<Relais>>,
    fini: Arc<AtomicBool>,
}

async fn partie(cc: Controleur, mbps: u32, lignes: &[Option<[Regle; 2]>]) -> Partie {
    let (h, mut rx) = hote(cc).await;
    let (fini, encodeur, demandes) = (Arc::new(AtomicBool::new(false)), Encodeur::new(1, mbps), Arc::new(AtomicU32::new(0)));
    let mut p = Partie { h: h.clone(), ids: vec![], invites: vec![], bilans: vec![], manettes: vec![], encodeur, demandes, sons: Default::default(), _relais: vec![], fini };
    for (n, l) in lignes.iter().enumerate() {
        let (id, i, recu, r) = invite(&h, &mut rx, &format!("Pote {n}"), *l).await;
        let (b, m) = (Arc::new(Mutex::new(Bilan::default())), Arc::new(Manette::default()));
        tokio::spawn(invite_lit(recu, b.clone()));
        lance_manette(i.clone(), m.clone(), p.fini.clone());
        p.ids.push(id);
        p.invites.push(i);
        p.bilans.push(b);
        p.manettes.push(m);
        p._relais.push(r);
    }
    let (ids, manettes, e, d) = (p.ids.clone(), p.manettes.clone(), p.encodeur.clone(), p.demandes.clone());
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            match m {
                DeInvite::Manette { id, v } => manettes[ids.iter().position(|i| *i == id).unwrap()].recoit(&v),
                DeInvite::ImageCle { .. } => {
                    d.fetch_add(1, Relaxed);
                    e.cle.store(true, Relaxed);
                }
                DeInvite::Parti { id } => println!("  parti : {id}"),
                _ => {}
            }
        }
    });
    *p.encodeur.clients.lock().unwrap() = p.ids.clone();
    p.encodeur.lance(h.clone(), p.fini.clone());
    lance_son(h, p.ids.clone(), p.fini.clone(), p.sons.clone());
    p
}

impl Partie {
    async fn bilan(&self, autre: Option<(usize, Arc<Encodeur>)>) {
        let liens: Vec<_> = self.ids.iter().zip(&self.invites).map(|(id, i)| (self.h.lien(*id), i.lien())).collect();
        self.fini.store(true, Relaxed);
        sleep(Duration::from_millis(700)).await;
        let mut envoyees = vec![self.encodeur.envoyees.load(Relaxed); self.ids.len()];
        if let Some((n, e)) = autre {
            envoyees[n] = e.envoyees.load(Relaxed);
        }
        for n in 0..self.ids.len() {
            let (mut b, m) = (self.bilans[n].lock().unwrap(), &self.manettes[n]);
            println!("  invité {n} | hôte : {} | invité : {}", affiche(liens[n].0), affiche(liens[n].1));
            println!("    images : {} reçues sur {} ({:.1} % perdues), {} clés, {} en désordre, {} trous > 100 ms (pire {:.0} ms)",
                b.images.len(), envoyees[n], 100. - 100. * b.images.len() as f32 / envoyees[n].max(1) as f32, b.cles, b.desordre, b.trous, b.pire_trou);
            let lentes = b.lentes_au_debut;
            println!("    latence image : {} ({} de plus de 100 ms dans la 1re seconde)", stats(&mut b.images), lentes);
            println!("    son : {} paquets sur {}, {} en désordre, latence {}", { b.son.len() }, self.sons.load(Relaxed), { b.son_desordre }, stats(&mut b.son));
            println!("    manette : {} appuis reçus sur {}, tenue min {:.1} ms, débranchée {}, latence {}", m.recus.load(Relaxed), m.appuis.load(Relaxed),
                m.tenue_min_us.load(Relaxed) as f32 / 1000., m.debranchee.load(Relaxed), stats(&mut m.latences.lock().unwrap()));
        }
        println!("  demandes d'image clé : {}, video() le plus long : {} µs", self.demandes.load(Relaxed), self.encodeur.pousse_max_us.load(Relaxed));
        for i in &self.invites {
            i.ferme().await;
        }
        self.h.ferme().await;
    }
}

async fn essai_local(cc: Controleur, s: u64) {
    println!("== 4 invités en local, 20 Mb/s chacun, {s} s, {cc:?}");
    let p = partie(cc, 20, &[None; 4]).await;
    sleep(Duration::from_secs(s)).await;
    p.bilan(None).await;
}

fn ligne(delai_ms: f32, gigue_ms: f32, perte: f32, mbps: f32) -> Option<[Regle; 2]> {
    let r = Regle { delai_ms, gigue_ms, perte, mbps, ..PARFAIT };
    Some([r, Regle { mbps: if mbps > 0. { 5. } else { 0. }, ..r }])
}

async fn essai_bride(cc: Controleur, s: u64) {
    println!("== invité 0 : 15 ms + 5 de gigue, 2 % de pertes, 12 Mb/s au lieu de 20 ; les 3 autres en local, {cc:?}");
    let p = partie(cc, 20, &[ligne(15., 5., 0.02, 12.), None, None, None]).await;
    let mut sature = None;
    for n in 0..s {
        sleep(Duration::from_secs(1)).await;
        let l = p.h.lien(p.ids[0]);
        if n < 6 || n % 4 == 0 {
            println!("  {:2} s | {}", n + 1, affiche(l));
        }
        if sature.is_none() && l.is_some_and(|l| l.sature) {
            sature = Some(n + 1);
        }
    }
    println!("  saturation signalée au bout de {sature:?} s");
    let avant = p.bilans[0].lock().unwrap().images.len();
    println!("  -> comme le ferait l'appli : l'invité 0 passe à 6 Mb/s (nouveau flux)");
    p.encodeur.clients.lock().unwrap().retain(|i| *i != p.ids[0]);
    let e2 = Encodeur::new(2, 6);
    e2.clients.lock().unwrap().push(p.ids[0]);
    e2.lance(p.h.clone(), p.fini.clone());
    p.bilans[0].lock().unwrap().images.clear();
    (p.bilans[0].lock().unwrap().trous, p.bilans[0].lock().unwrap().pire_trou) = (0, 0.);
    for _ in 0..s / 4 {
        sleep(Duration::from_secs(4)).await;
        println!("  {}", affiche(p.h.lien(p.ids[0])));
    }
    println!("  (invité 0 : bilan de la seconde partie, {avant} images reçues dans la première)");
    p.bilan(Some((0, e2))).await;
}

async fn essai_lignes(cc: Controleur, s: u64, une: Option<usize>) {
    let lignes = [
        ("fibre 10 ms, 100 Mb/s, sans perte", 20, ligne(5., 1., 0., 100.)),
        ("fibre 30 ms, 50 Mb/s, 0,5 % de pertes", 20, ligne(15., 3., 0.005, 50.)),
        ("wifi 30 ms, 40 Mb/s, 2 % de pertes", 20, ligne(15., 8., 0.02, 40.)),
        ("loin 80 ms, 40 Mb/s, 1 % de pertes", 20, ligne(40., 3., 0.01, 40.)),
        ("ADSL 40 ms, 12 Mb/s pour 8 demandés, 3 % de pertes", 8, ligne(20., 5., 0.03, 12.)),
        ("juste assez : 25 Mb/s pour 20 demandés, 20 ms, sans perte", 20, ligne(10., 2., 0., 25.)),
        ("trop court : 10 Mb/s pour 20 demandés, 20 ms, sans perte", 20, ligne(10., 2., 0., 10.)),
    ];
    for (_, (nom, mbps, l)) in lignes.into_iter().enumerate().filter(|(n, _)| une.is_none_or(|u| u == *n)) {
        println!("== {nom}, {cc:?}");
        let p = partie(cc, mbps, &[l]).await;
        sleep(Duration::from_secs(s)).await;
        p.bilan(None).await;
    }
}

async fn attend_parti(rx: &mut Rx, t: Instant, quoi: &str) {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
            Ok(Some(DeInvite::Parti { .. })) => return println!("  {quoi} : vu en {:.0} ms", t.elapsed().as_secs_f32() * 1000.),
            Ok(Some(_)) => {}
            r => return println!("  {quoi} : PAS VU ({r:?})"),
        }
    }
}

async fn attend_coupe(rx: &mut Receiver<DeHote>, t: Instant, quoi: &str) {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), rx.recv()).await {
            Ok(Some(DeHote::Coupe(r) | DeHote::Refuse(r))) => return println!("  {quoi} : vu en {:.0} ms, « {r} »", t.elapsed().as_secs_f32() * 1000.),
            Ok(Some(_)) => {}
            r => return println!("  {quoi} : PAS VU ({r:?})"),
        }
    }
}

async fn essai_coupures() {
    println!("== départs et coupures");
    let (h, mut rx) = hote(Controleur::default()).await;
    let calme = ligne(10., 2., 0., 50.);
    let (_, i, _r, _l) = invite(&h, &mut rx, "Propre", calme).await;
    let t = Instant::now();
    i.ferme().await;
    attend_parti(&mut rx, t, "un invité qui ferme").await;

    let (_, i, _r, _l) = invite(&h, &mut rx, "Lâché", calme).await;
    let t = Instant::now();
    drop(i);
    attend_parti(&mut rx, t, "un invité dont on lâche la poignée").await;

    let (_, _i, mut r, l) = invite(&h, &mut rx, "Débranché", calme).await;
    let t = Instant::now();
    l.unwrap().regles.lock().unwrap().iter_mut().for_each(|r| r.coupe = true);
    attend_parti(&mut rx, t, "câble arraché, côté hôte").await;
    attend_coupe(&mut r, t, "câble arraché, côté invité").await;

    let (id, i, mut r, l) = invite(&h, &mut rx, "Hoquet", calme).await;
    let l = l.unwrap();
    l.regles.lock().unwrap().iter_mut().for_each(|r| r.coupe = true);
    i.manette(&json!({"t": "g", "b": 1, "l": [0, 0], "a": [0, 0, 0, 0]}));
    i.manette(&json!({"t": "g", "b": 0, "l": [0, 0], "a": [0, 0, 0, 0]}));
    sleep(Duration::from_secs(3)).await;
    l.regles.lock().unwrap().iter_mut().for_each(|r| r.coupe = false);
    let (t, mut b) = (Instant::now(), vec![]);
    while b.len() < 2 {
        if let Ok(Some(DeInvite::Manette { v, .. })) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            b.push(v["b"].clone());
        } else {
            break;
        }
    }
    println!("  coupure de 3 s pendant un appui : {b:?} arrivés {:.0} ms après le retour, lien {}", t.elapsed().as_secs_f32() * 1000., affiche(h.lien(id)));

    let t = Instant::now();
    h.vire(id, "Allez, dehors.");
    attend_coupe(&mut r, t, "viré").await;
    attend_parti(&mut rx, t, "viré, côté hôte").await;

    let (_, _i, mut r, _l) = invite(&h, &mut rx, "Dernier", calme).await;
    let t = Instant::now();
    h.ferme().await;
    println!("  ferme() a pris {:.0} ms", t.elapsed().as_secs_f32() * 1000.);
    attend_coupe(&mut r, t, "l'hôte ferme").await;
    attend_parti(&mut rx, t, "l'hôte ferme, côté hôte").await;
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let a: Vec<String> = std::env::args().collect();
    let s = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    let cc = match a.last().map(String::as_str) {
        Some("cubic") => Controleur::Cubic,
        Some("bbr3") => Controleur::Bbr3,
        _ => Controleur::default(),
    };
    match a.get(1).map(String::as_str) {
        Some("local") => essai_local(cc, s).await,
        Some("bride") => essai_bride(cc, s).await,
        Some("lignes") => essai_lignes(cc, s, a.get(3).and_then(|n| n.parse().ok())).await,
        Some("coupures") => essai_coupures().await,
        Some("debut") => {
            let p = partie(cc, 20, &[ligne(15., 3., 0., 50.)]).await;
            sleep(Duration::from_secs(s)).await;
            p.bilan(None).await;
        }
        _ => println!("essais : local, bride, lignes, coupures"),
    }
}
