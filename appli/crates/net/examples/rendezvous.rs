//! Essai avec les vrais services publics d'iroh, entre deux processus :
//!
//!     cargo run --release -p canape-net --example rendezvous -- hote [secondes] [bbr3]
//!     cargo run --release -p canape-net --example rendezvous -- invite <invitation> [identite]
//!
//! `identite` : n'utilise que l'identité de l'hôte (ni le relais ni les adresses de l'invitation), pour vérifier
//! la découverte publique. Avec CANAPE_ECOUTE=127.0.0.1, pas de question du pare-feu : on passe d'abord par le
//! relais public, puis en direct par 127.0.0.1.

use std::time::{Duration, Instant};

use canape_net::{Banc, Controleur, DeHote, DeInvite, Hote, Invite, Reglages};
use tokio::time::{sleep, timeout};

fn us() -> u64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_micros() as u64
}

async fn hote(secondes: u64, controle: Controleur) -> anyhow::Result<()> {
    let t = Instant::now();
    let (h, mut rx) = Hote::demarre_banc(Reglages { max_invites: 4, local_seulement: false, ..Default::default() }, Banc { controle, ..Default::default() }).await?;
    eprintln!("hôte prêt en {} ms", t.elapsed().as_millis());
    let mut invitation = h.invitation();
    println!("{invitation}");
    let mut ids: Vec<u32> = vec![];
    let (mut tic, mut seq, mut cle) = (tokio::time::interval(Duration::from_millis(33)), 0u32, true);
    while t.elapsed() < Duration::from_secs(secondes) {
        tokio::select! {
            e = rx.recv() => match e {
                Some(DeInvite::Arrive { id, .. }) => ids.push(id),
                Some(DeInvite::Parti { id }) => ids.retain(|i| *i != id),
                Some(DeInvite::ImageCle { .. }) => cle = true,
                Some(_) => {}
                None => break,
            },
            _ = tic.tick() => {
                if h.invitation() != invitation {
                    invitation = h.invitation(); // un relais ou une adresse de plus
                    eprintln!("l'invitation change au bout de {} ms", t.elapsed().as_millis());
                }
                let mut b = vec![0; 24 + 4000]; // 1 Mb/s : on ne charge pas le relais public
                (b[0], b[1], b[2]) = (1, cle as u8, 1);
                b[8..12].copy_from_slice(&seq.to_le_bytes());
                b[16..24].copy_from_slice(&us().to_le_bytes());
                seq += 1;
                if seq % 30 == 0 {
                    ids.iter().filter_map(|id| h.lien(*id)).for_each(|l| eprintln!("{l:?}"));
                }
                ids.iter().for_each(|id| h.video(*id, cle, b.clone().into()));
                cle = false;
            }
        }
    }
    h.ferme().await;
    Ok(())
}

async fn invite(invitation: &str, par_identite: bool) -> anyhow::Result<()> {
    let t = Instant::now();
    let (i, mut rx) = Invite::rejoint_banc(invitation, "Essai", false, Banc { par_identite, ..Default::default() }, "").await?;
    println!("  connecté en {} ms", t.elapsed().as_millis());
    let (mut avant, mut images, mut relais, mut direct) = (None, 0, vec![], vec![]);
    while t.elapsed() < Duration::from_secs(8) {
        match timeout(Duration::from_millis(100), rx.recv()).await {
            Ok(Some(DeHote::Entre)) => println!("  entré en {} ms", t.elapsed().as_millis()),
            Ok(Some(DeHote::Video(d))) => {
                images += 1;
                let l = us().saturating_sub(u64::from_le_bytes(d[16..24].try_into()?)) as f32 / 1000.;
                if avant == Some(true) { direct.push(l) } else { relais.push(l) }
            }
            Ok(Some(e)) => println!("  {e:?}"),
            Ok(None) => break,
            Err(_) => {}
        }
        if let Some(l) = i.lien() && avant != Some(l.direct) {
            avant = Some(l.direct);
            println!("  {} ms : {}, aller-retour {:.1} ms", t.elapsed().as_millis(), if l.direct { "en direct" } else { "par le relais" }, l.rtt_ms);
        }
    }
    let moy = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    println!("  {images} images ; latence par le relais {:.1} ms ({}), en direct {:.1} ms ({})", moy(&relais), relais.len(), moy(&direct), direct.len());
    i.ferme().await;
    sleep(Duration::from_millis(100)).await;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("hote") => hote(a.get(2).and_then(|s| s.parse().ok()).unwrap_or(60), if a.get(3).is_some_and(|c| c == "bbr3") { Controleur::Bbr3 } else { Controleur::default() }).await,
        Some("invite") if a.len() > 2 => invite(&a[2], a.get(3).is_some_and(|m| m == "identite")).await,
        _ => anyhow::bail!("rendezvous hote [secondes] | rendezvous invite <invitation> [identite]"),
    }
}
