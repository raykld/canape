//! Un petit relais UDP qui imite une mauvaise connexion : délai, gigue, pertes, débit limité avec sa file
//! d'attente (comme une box). Un relais par invité.
//!
//! L'hôte n'écoute qu'en 127.0.0.1 et l'invité qu'en ::1 : ils ne peuvent pas se joindre autrement, sinon iroh
//! trouverait vite un chemin direct et contournerait le relais.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::RngExt;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug)]
pub struct Regle {
    pub delai_ms: f32,
    pub gigue_ms: f32,
    /// 0.02 = 2 %
    pub perte: f32,
    /// 0 : pas de limite
    pub mbps: f32,
    /// Taille de la file d'attente du goulot ; au-delà, les paquets sont jetés.
    pub file_ms: f32,
    pub coupe: bool,
}

pub const PARFAIT: Regle = Regle { delai_ms: 0., gigue_ms: 0., perte: 0., mbps: 0., file_ms: 200., coupe: false };

pub struct Relais {
    pub adresse: SocketAddr,
    /// Vers l'invité, puis vers l'hôte. Modifiables à chaud.
    pub regles: Arc<Mutex<[Regle; 2]>>,
}

fn prise(a: &str) -> UdpSocket {
    let s = std::net::UdpSocket::bind(a).unwrap();
    let r = socket2::SockRef::from(&s);
    r.set_recv_buffer_size(8 << 20).unwrap();
    r.set_send_buffer_size(8 << 20).unwrap();
    s.set_nonblocking(true).unwrap();
    UdpSocket::from_std(s).unwrap()
}

impl Relais {
    pub fn new(hote: SocketAddr, vers_invite: Regle, vers_hote: Regle) -> Relais {
        let (devant, derriere) = (Arc::new(prise("[::1]:0")), Arc::new(prise("127.0.0.1:0")));
        let adresse = devant.local_addr().unwrap();
        let regles = Arc::new(Mutex::new([vers_invite, vers_hote]));
        let invite = Arc::new(Mutex::new(None));
        tokio::spawn(sens(devant.clone(), derriere.clone(), Some(invite.clone()), move |_| Some(hote), regles.clone(), 1));
        tokio::spawn(sens(derriere, devant, None, move |_| *invite.lock().unwrap(), regles.clone(), 0));
        Relais { adresse, regles }
    }
}

async fn sens(de: Arc<UdpSocket>, vers: Arc<UdpSocket>, note: Option<Arc<Mutex<Option<SocketAddr>>>>,
              ou: impl Fn(()) -> Option<SocketAddr> + Send + 'static, regles: Arc<Mutex<[Regle; 2]>>, n: usize) {
    let (tx, mut rx) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    tokio::spawn(async move {
        while let Some((quand, d)) = rx.recv().await {
            if quand > Instant::now() {
                tokio::time::sleep_until(quand.into()).await;
            }
            if let Some(a) = ou(()) {
                let _ = vers.send_to(&d, a).await;
            }
        }
    });
    let (mut libre, mut dernier, mut gigue) = (Instant::now(), Instant::now(), 0f32);
    let mut b = vec![0; 65536];
    loop {
        let Ok((taille, a)) = de.recv_from(&mut b).await else { continue }; // Windows : ICMP d'une prise fermée
        if let Some(n) = &note {
            *n.lock().unwrap() = Some(a);
        }
        let r = regles.lock().unwrap()[n];
        let t = Instant::now();
        if r.coupe || rand::rng().random::<f32>() < r.perte {
            continue;
        }
        let mut depart = t;
        if r.mbps > 0. {
            libre = libre.max(t);
            if (libre - t).as_secs_f32() * 1000. > r.file_ms {
                continue; // file pleine
            }
            libre += Duration::from_secs_f32((taille + 28) as f32 * 8e-6 / r.mbps);
            depart = libre;
        }
        // la gigue varie doucement et ne change pas l'ordre des paquets, comme en vrai
        gigue = (gigue + (rand::rng().random::<f32>() - 0.5) * r.gigue_ms * 0.5).clamp(0., r.gigue_ms);
        let arrivee = (depart + Duration::from_secs_f32((r.delai_ms + gigue) / 1000.)).max(dernier);
        dernier = arrivee;
        let _ = tx.send((arrivee, b[..taille].to_vec()));
    }
}
