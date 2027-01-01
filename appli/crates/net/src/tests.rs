//! De vrais échanges, sur 127.0.0.1 seulement (rien ne sort, et le pare-feu de Windows ne demande rien).

use std::time::{Duration, Instant};

use bytes::Bytes;
use iroh::Endpoint;
use iroh::endpoint::{Connection, ConnectionError, RecvStream, SendStream};
use rand::RngExt;
use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;
use tokio::time::{sleep, timeout};

use crate::controle::{self, Message};
use crate::invitation::Invitation;
use crate::transport::{self, Banc};
use crate::{ALPN, DeHote, DeInvite, Hote, Invite, Reglages, VERSION};

fn banc() -> Banc {
    Banc { ecoute: "127.0.0.1".parse().ok(), ..Default::default() }
}

async fn hote(max_invites: usize) -> (Hote, Receiver<DeInvite>) {
    Hote::demarre_banc(Reglages { max_invites, local_seulement: true, ..Default::default() }, banc()).await.unwrap()
}

async fn rejoint(invitation: &str, nom: &str) -> (Invite, Receiver<DeHote>) {
    Invite::rejoint_banc(invitation, nom, true, banc(), "").await.unwrap()
}

async fn suivant<T>(rx: &mut Receiver<T>) -> T {
    timeout(Duration::from_secs(10), rx.recv()).await.expect("rien reçu en 10 s").expect("canal fermé")
}

async fn arrive(rx: &mut Receiver<DeInvite>) -> (u32, String) {
    loop {
        if let DeInvite::Arrive { id, nom, .. } = suivant(rx).await {
            return (id, nom);
        }
    }
}

async fn parti(rx: &mut Receiver<DeInvite>) -> u32 {
    loop {
        if let DeInvite::Parti { id } = suivant(rx).await {
            return id;
        }
    }
}

async fn refus(rx: &mut Receiver<DeHote>) -> String {
    match suivant(rx).await {
        DeHote::Refuse(t) => t,
        e => panic!("refus attendu, reçu {e:?}"),
    }
}

fn avec_code(h: &Hote, code: &str) -> String {
    Invitation { code: code.into(), ..Invitation::lit(&h.invitation()).unwrap() }.texte()
}

fn image(flux: u32, seq: u32, cle: bool, taille: usize) -> Bytes {
    let mut b = vec![seq as u8; 24 + taille];
    (b[0], b[1], b[2], b[3]) = (1, cle as u8, 1, 0);
    b[8..12].copy_from_slice(&seq.to_le_bytes());
    b[12..16].copy_from_slice(&flux.to_le_bytes());
    b.into()
}

/// Un client qui parle le protocole à la main, pour mal se tenir.
async fn brut(h: &Hote) -> (Endpoint, Connection) {
    let e = transport::prise(false, true, &banc()).await.unwrap();
    let c = e.connect(Invitation::lit(&h.invitation()).unwrap().adresse(), ALPN).await.unwrap();
    (e, c)
}

fn bonjour(code: &str) -> Bytes {
    controle::emballe(&Message::Bonjour { version: VERSION, nom: "Pirate".into(), code: code.into(), appli: String::new() })
}

async fn fin(c: &Connection) -> String {
    match timeout(Duration::from_secs(10), c.closed()).await.expect("toujours connecté") {
        ConnectionError::ApplicationClosed(a) => String::from_utf8_lossy(&a.reason).into(),
        e => format!("{e:#}"),
    }
}

/// Un pirate qui a le bon code, une fois entré.
async fn brut_entre(h: &Hote, rx: &mut Receiver<DeInvite>) -> (Endpoint, Connection, SendStream, RecvStream, u32) {
    let (e, c) = brut(h).await;
    let (mut s, r) = c.open_bi().await.unwrap();
    s.write_chunk(bonjour(&h.code())).await.unwrap();
    let (id, _) = arrive(rx).await;
    (e, c, s, r, id)
}

#[tokio::test(flavor = "multi_thread")]
async fn une_partie_normale() {
    let (h, mut rx) = hote(4).await;
    let message = format!("Salut !\n« {} » à ce soir", h.invitation().to_lowercase());
    let (i, mut ri) = rejoint(&message, " Tom\u{202e}\n ").await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    let (id, nom) = arrive(&mut rx).await;
    assert_eq!(nom, "Tom");
    assert!(h.lien(id).is_some_and(|l| l.direct) && i.lien().is_some_and(|l| l.direct));

    (0..1000).for_each(|n| i.json(&json!({"t": "k", "n": n})));
    (0..1000).for_each(|n| h.json(id, &json!({"n": n})));
    for n in 0..1000 {
        assert!(matches!(suivant(&mut rx).await, DeInvite::Json { v, .. } if v["n"] == n));
        assert!(matches!(suivant(&mut ri).await, DeHote::Json(v) if v["n"] == n));
    }

    // une image P d'abord : elle ne doit pas partir, et l'hôte doit demander une image clé
    h.video(id, false, image(1, 5, false, 1000));
    assert!(matches!(suivant(&mut rx).await, DeInvite::ImageCle { .. }));
    h.video(id, true, image(1, 6, true, 300_000));
    (7..12).for_each(|n| h.video(id, false, image(1, n, false, 20_000)));
    h.video(id, true, image(2, 0, true, 100_000)); // la qualité change
    let mut vues = vec![];
    while vues.last() != Some(&(2, 0)) {
        if let DeHote::Video(d) = suivant(&mut ri).await {
            vues.push((d[12], d[8]));
        }
    }
    assert!(vues.is_sorted() && (vues.len() == 1 || vues[0] == (1, 6)), "{vues:?}");

    // du son normal, et du son trop gros pour un datagramme
    for (seq, taille) in [(0u32, 200), (1, 6000), (2, 200)] {
        let mut b = vec![9; 16 + taille];
        (b[0], b[1], b[2], b[3]) = (2, 0, 0, 0);
        b[4..8].copy_from_slice(&seq.to_le_bytes());
        h.son(id, b.into());
        assert!(matches!(suivant(&mut ri).await, DeHote::Son(d) if d[4] == seq as u8 && d.len() == 16 + taille));
    }

    i.image_cle();
    assert!(matches!(suivant(&mut rx).await, DeInvite::ImageCle { .. }));
    i.ferme().await;
    assert_eq!(parti(&mut rx).await, id);
    assert!(h.lien(id).is_none() && i.lien().is_none());
    h.video(id, true, image(1, 0, true, 10)); // plus personne : sans effet
    h.ferme().await;
    assert!(Invite::rejoint_banc("CANAPE-ABCDEF", "x", true, banc(), "").await.is_err_and(|e| e.to_string().contains("abîmée")));
}

#[tokio::test(flavor = "multi_thread")]
async fn mauvais_code_et_verrou() {
    let (h, mut rx) = hote(4).await;
    let faux = if h.code() == "22222222" { "33333333" } else { "22222222" };

    // une seule identité qui insiste : 5 essais, puis refus même avec le bon code
    let e = transport::prise(false, true, &banc()).await.unwrap();
    let adresse = Invitation::lit(&h.invitation()).unwrap().adresse();
    let essai = async |code: &str| {
        let c = e.connect(adresse.clone(), ALPN).await.unwrap();
        let (mut s, _r) = c.open_bi().await.unwrap();
        s.write_chunk(bonjour(code)).await.unwrap();
        fin(&c).await
    };
    for _ in 0..5 {
        assert_eq!(essai(faux).await, "Mauvais code.");
    }
    assert_eq!(essai(&h.code()).await, "Trop d'essais, attends une minute.");

    // un vrai invité passe quand même, un peu moins vite, même pendant qu'on essaie des codes à la chaîne
    let mut pirates = vec![];
    for _ in 0..6 {
        pirates.push(rejoint(&avec_code(&h, faux), "Pirate").await);
    }
    let t = Instant::now();
    let (_i, mut ri) = rejoint(&h.invitation(), "Vrai").await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    println!("vrai invité entré en {} ms derrière 6 pirates", t.elapsed().as_millis());
    assert!(t.elapsed() < Duration::from_secs(6));
    for (_, r) in &mut pirates {
        assert_eq!(refus(r).await, "Mauvais code.");
        assert!(r.recv().await.is_none(), "rien après un refus");
    }
    assert_eq!(arrive(&mut rx).await.1, "Vrai", "aucun pirate n'est entré");
    h.ferme().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn le_cinquieme() {
    let (h, mut rx) = hote(4).await;
    let mut dedans = vec![];
    for n in 0..4 {
        let (i, mut r) = rejoint(&h.invitation(), "Léo").await;
        assert!(matches!(suivant(&mut r).await, DeHote::Entre));
        let (id, nom) = arrive(&mut rx).await;
        assert_eq!(nom, if n == 0 { "Léo".into() } else { format!("Léo {}", n + 1) });
        dedans.push((i, r, id));
    }
    let (_i, mut r) = rejoint(&h.invitation(), "Cinq").await;
    assert_eq!(refus(&mut r).await, "C'est complet (4 max).");
    let (i, _r, id) = dedans.remove(1);
    drop(i);
    assert_eq!(parti(&mut rx).await, id);
    let (_i, mut r) = rejoint(&h.invitation(), "Cinq").await;
    assert!(matches!(suivant(&mut r).await, DeHote::Entre));
    h.vire(dedans[0].2, "Dehors\n!");
    assert!(matches!(suivant(&mut dedans[0].1).await, DeHote::Coupe(t) if t == "Dehors!"));
    drop(h); // lâcher la partie la ferme
    assert!(matches!(suivant(&mut dedans[1].1).await, DeHote::Coupe(t) if t.contains("arrêté")));
}

#[tokio::test(flavor = "multi_thread")]
async fn inconnus_hostiles() {
    let (h, mut rx) = hote(4).await;
    // 40 connexions qui ne disent rien : un vrai invité entre quand même tout de suite
    let mut muets = vec![];
    for _ in 0..40 {
        let (e, c) = brut(&h).await;
        muets.push((e, c, Instant::now()));
    }
    let t = Instant::now();
    let (_i, mut ri) = rejoint(&h.invitation(), "Vrai").await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    arrive(&mut rx).await;
    for (_, c, depuis) in &muets {
        fin(c).await;
        assert!(depuis.elapsed() < Duration::from_secs(9));
    }

    // des bonjours pourris
    let mut hasard = [0u8; 900];
    rand::rng().fill(&mut hasard);
    let mut bruit = 900u32.to_le_bytes().to_vec();
    bruit.extend_from_slice(&hasard);
    let vieux = controle::emballe(&Message::Bonjour { version: 99, nom: String::new(), code: h.code(), appli: String::new() });
    for (debut, reponse) in [
        (Bytes::from_static(&[255; 4]), "illisible"), // 4 Go annoncés
        (Bytes::from_static(b"\x03\0\0\0{]!"), "illisible"),
        (bruit.into(), "illisible"),
        (controle::emballe(&Message::Entre), "illisible"),
        (controle::emballe(&Message::Json { v: json!("x".repeat(5000)) }), "illisible"),
        (vieux, "même version"),
    ] {
        let (_e, c) = brut(&h).await;
        let (mut s, _r) = c.open_bi().await.unwrap();
        s.write_chunk(debut).await.unwrap();
        let raison = fin(&c).await;
        assert!(raison.contains(reponse), "{raison}");
    }

    // une appli qui parle un autre protocole
    let e = transport::prise(false, true, &banc()).await.unwrap();
    assert!(e.connect(Invitation::lit(&h.invitation()).unwrap().adresse(), b"autre/1").await.is_err());
    h.ferme().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_hostile() {
    let (h, mut rx) = hote(4).await;
    let (bon, mut rb) = rejoint(&h.invitation(), "Vrai").await;
    assert!(matches!(suivant(&mut rb).await, DeHote::Entre));
    arrive(&mut rx).await;
    let (_e, c, mut s, _r, id) = brut_entre(&h, &mut rx).await;

    // des flux en masse : pas un de plus que prévu
    assert!(timeout(Duration::from_millis(300), c.open_uni()).await.is_err(), "aucun flux à sens unique");
    assert!(timeout(Duration::from_millis(300), c.open_bi()).await.is_err(), "un seul flux de contrôle");

    // du JSON pourri est ignoré, le suivant passe ; les parenthèses en cascade ne font pas déborder la pile
    let cascade = format!("{{\"t\":\"json\",\"v\":{}", "[".repeat(200_000));
    for pourri in [&b"pas du json"[..], b"", b"{\"t\":\"json\"}", b"{\"t\":\"inconnu\"}", cascade.as_bytes(), &[0xff; 64]] {
        let mut b = (pourri.len() as u32).to_le_bytes().to_vec();
        b.extend_from_slice(pourri);
        s.write_chunk(b.into()).await.unwrap();
    }
    s.write_chunk(controle::emballe(&Message::Json { v: json!("après") })).await.unwrap();
    assert!(matches!(suivant(&mut rx).await, DeInvite::Json { v: Value::String(t), .. } if t == "après"));

    // des datagrammes au hasard, dont de fausses manettes
    for n in 0..20_000 {
        let mut b = vec![0u8; rand::rng().random_range(0..200)];
        rand::rng().fill(&mut b[..]);
        if n % 2 == 0 && !b.is_empty() {
            b[0] = 4;
        }
        let _ = c.send_datagram(b.into());
        if n % 100 == 0 {
            sleep(Duration::from_millis(1)).await;
        }
    }
    // l'autre invité joue toujours
    bon.json(&json!("toujours là"));
    let mut fausses = 0;
    loop {
        match suivant(&mut rx).await {
            DeInvite::Json { v, .. } if v == "toujours là" => break,
            DeInvite::Manette { v, .. } => {
                fausses += 1;
                assert!(v["t"] == "g" || v["t"] == "gx");
            }
            e => panic!("{e:?}"),
        }
    }
    println!("{fausses} fausses manettes lisibles sur 20 000 datagrammes");

    // un message énorme : dehors
    s.write_chunk(Bytes::from_static(&[255; 4])).await.unwrap();
    assert!(fin(&c).await.contains("coupée"));
    assert_eq!(parti(&mut rx).await, id);

    // un invité qui inonde de messages est ralenti, pas l'hôte
    let (_e, c, mut s, _r, id) = brut_entre(&h, &mut rx).await;
    let inonde = tokio::spawn(async move {
        let m = controle::emballe(&Message::Json { v: json!(0) });
        while s.write_chunk(m.clone()).await.is_ok() {}
    });
    let (t, mut n) = (Instant::now(), 0);
    while t.elapsed() < Duration::from_secs(2) {
        suivant(&mut rx).await;
        n += 1;
    }
    println!("{n} messages acceptés en 2 s d'inondation");
    assert!(n < 12_000);
    h.vire(id, "");
    fin(&c).await;
    inonde.await.unwrap();
    assert_eq!(parti(&mut rx).await, id);
    assert!(bon.lien().is_some());
    h.ferme().await;
}

/// L'appli de l'invité ne lit plus rien pendant 3 s : pas de retard accumulé, et ça repart proprement.
#[tokio::test(flavor = "multi_thread")]
async fn appli_a_la_traine() {
    let (h, mut rx) = hote(1).await;
    let (_i, mut ri) = rejoint(&h.invitation(), "Lent").await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    let (id, _) = arrive(&mut rx).await;
    let (mut tic, mut cle, mut avant, mut lus) = (tokio::time::interval(Duration::from_millis(10)), true, None, vec![]);
    for seq in 0..500u32 {
        tic.tick().await;
        while let Ok(e) = rx.try_recv() {
            cle |= matches!(e, DeInvite::ImageCle { .. });
        }
        h.video(id, cle, image(1, seq, std::mem::take(&mut cle), 5000));
        if seq < 300 {
            continue;
        }
        while let Ok(DeHote::Video(d)) = ri.try_recv() {
            let n = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
            assert!(d[1] & 1 != 0 || avant == Some(n - 1), "image {n} après {avant:?}");
            avant = Some(n);
            lus.push((seq, n));
        }
    }
    let gardees = lus.iter().filter(|l| l.0 == 300).count();
    assert!(gardees <= 101, "{gardees} images en retard");
    assert!(avant > Some(480), "{avant:?}");
    h.ferme().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn autre_version() {
    let e = transport::prise(true, true, &banc()).await.unwrap();
    e.set_alpns(vec![b"canape/2".to_vec()]);
    let port = e.bound_sockets().iter().find(|a| a.is_ipv4()).unwrap().port();
    let ips = vec![std::net::Ipv4Addr::LOCALHOST];
    let texte = Invitation { id: e.id(), code: "22222222".into(), relais: None, port, ips }.texte();
    let porte = tokio::spawn(async move { while let Some(i) = e.accept().await { let _ = i.await; } });
    let t = Instant::now();
    let r = Invite::rejoint_banc(&texte, "x", true, banc(), "").await;
    assert!(r.is_err_and(|e| e.to_string().contains("même version")));
    assert!(t.elapsed() < Duration::from_secs(3));
    porte.abort();
}

/// Un faux hôte (invitation piégée) ne doit pas faire planter l'invité.
#[tokio::test(flavor = "multi_thread")]
async fn hote_hostile() {
    let e = transport::prise(true, true, &banc()).await.unwrap();
    let port = e.bound_sockets().iter().find(|a| a.is_ipv4()).unwrap().port();
    let ips = vec![std::net::Ipv4Addr::LOCALHOST];
    let texte = Invitation { id: e.id(), code: "22222222".into(), relais: None, port, ips }.texte();
    let faux = tokio::spawn(async move {
        let c = e.accept().await.unwrap().accept().unwrap().await.unwrap();
        let (mut s, _r) = c.accept_bi().await.unwrap();
        s.write_chunk(controle::emballe(&Message::Entre)).await.unwrap();
        s.write_chunk(Bytes::from_static(b"\x04\0\0\0nul!")).await.unwrap();
        let envoie = async |d: Bytes| {
            let mut s = c.open_uni().await.unwrap();
            let _ = s.write_chunk(d).await;
            let _ = s.finish();
        };
        for n in 0..3000u32 {
            let mut b = vec![0u8; rand::rng().random_range(0..300)];
            rand::rng().fill(&mut b[..]);
            if let Some(o) = b.first_mut() {
                *o = [1, 2, 5, *o][n as usize % 4];
            }
            let _ = c.send_datagram(b.clone().into());
            envoie(b.into()).await;
        }
        envoie(vec![1; 9 << 20].into()).await; // plus gros que permis
        envoie(image(7, 3, false, 100)).await; // une image P sans son image clé
        let mut dernier = c.open_uni().await.unwrap();
        dernier.write_chunk(image(7, 4, true, 100)).await.unwrap();
        dernier.finish().unwrap();
        s.write_chunk(controle::emballe(&Message::Json { v: json!("fin") })).await.unwrap();
        sleep(Duration::from_millis(500)).await;
        c.close(77u32.into(), &[0xff, 0x07, b'!']);
        e.close().await;
    });
    let (i, mut r) = rejoint(&texte, "Vrai").await;
    let (mut finale, mut json) = (false, false);
    let coupe = loop {
        match suivant(&mut r).await {
            DeHote::Video(d) => {
                assert!(d[1] & 1 != 0 || d[12] != 7 || d[8] != 3, "image P orpheline livrée");
                finale |= d[12] == 7 && d[8] == 4 && d.len() == 124;
            }
            DeHote::Json(v) => json |= v == "fin",
            DeHote::Coupe(t) => break t,
            _ => {}
        }
    };
    assert!(finale && json);
    assert_eq!(coupe, "\u{fffd}!");
    drop(i);
    faux.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn pote_enregistre() {
    let en = |cle: [u8; 32], code: String| async move {
        Invite::rejoint_banc(&code, "Lina", true, Banc { cle: Some(cle), ..banc() }, "0.2.0").await.unwrap()
    };
    let (h, mut rx) = hote(4).await;
    let faux = avec_code(&h, if h.code() == "22222222" { "33333333" } else { "22222222" });
    assert_eq!(crate::hote_de(&faux), crate::hote_de(&h.invitation()));

    // la première fois, il faut le code ; l'hôte apprend son identité
    let (i, mut ri) = en([5; 32], h.invitation()).await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    let DeInvite::Arrive { qui, ami, appli, .. } = suivant(&mut rx).await else { panic!() };
    assert!(!ami && appli == "0.2.0");
    // la mise à jour : seulement pour ceux qui sont assis
    let exe: Bytes = (0..200_000u32).map(|x| x as u8).collect::<Vec<_>>().into();
    assert!(i.telecharge(|_, _| {}).await.is_err(), "rien à donner");
    h.propose(exe.clone());
    assert_eq!(i.telecharge(|_, _| {}).await.unwrap(), exe);
    let e = transport::prise(false, true, &banc()).await.unwrap();
    let c = e.connect(Invitation::lit(&h.invitation()).unwrap().adresse(), crate::ALPN_MAJ).await.unwrap();
    // l'hôte raccroche, parfois avant même qu'on ait pu demander
    if let Ok((mut s, mut r)) = c.open_bi().await {
        let _ = s.write_all(b"maj").await;
        assert!(r.read_exact(&mut [0; 4]).await.is_err(), "un inconnu ne télécharge rien");
    }
    i.ferme().await;
    parti(&mut rx).await;

    // enregistré : plus besoin du code, mais seulement pour lui
    h.ami(&qui, true);
    let (i, mut ri) = en([5; 32], faux.clone()).await;
    assert!(matches!(suivant(&mut ri).await, DeHote::Entre));
    assert!(matches!(suivant(&mut rx).await, DeInvite::Arrive { ami: true, .. }));
    let (_x, mut rx2) = en([6; 32], faux.clone()).await;
    assert_eq!(refus(&mut rx2).await, "Mauvais code.");
    i.ferme().await;
    parti(&mut rx).await;

    // oublié : comme un inconnu
    h.ami(&qui, false);
    let (_i, mut ri) = en([5; 32], faux).await;
    assert_eq!(refus(&mut ri).await, "Mauvais code.");
    h.ferme().await;
}
