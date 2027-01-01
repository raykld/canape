//! Le flux de contrôle : des messages JSON précédés de leur taille (u32 petit-boutiste).
//! `{"t":"json","v":...}` porte un message de l'appli, le reste est à nous.

use std::time::Duration;

use anyhow::{Result, bail};
use bytes::Bytes;
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

/// Plus gros message accepté une fois entré, et avant d'être entré.
pub const TAILLE_MAX: usize = 256 << 10;
pub const BONJOUR_MAX: usize = 1 << 10;

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Message {
    /// Le premier message de l'invité, et le seul lu tant qu'il n'est pas entré.
    Bonjour {
        version: u64,
        nom: String,
        code: String,
        #[serde(default)]
        appli: String,
    },
    Entre,
    Json { v: Value },
    ImageCle,
}

pub fn emballe(m: &Message) -> Bytes {
    let mut b = vec![0; 4];
    // un Value se sérialise toujours ; au pire on envoie un message vide, que l'autre ignore
    if serde_json::to_writer(&mut b, m).is_err() {
        b.truncate(4);
    }
    let n = (b.len() - 4) as u32;
    b[..4].copy_from_slice(&n.to_le_bytes());
    b.into()
}

/// Lit un message. `Ok(None)` : illisible mais bien délimité, on peut continuer.
pub async fn lit(r: &mut RecvStream, max: usize) -> Result<Option<Message>> {
    let mut n = [0; 4];
    r.read_exact(&mut n).await?;
    let n = u32::from_le_bytes(n) as usize;
    if n > max {
        bail!("message trop gros ({n} octets)");
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b).await?;
    Ok(serde_json::from_slice(&b).ok())
}

/// Écrit les messages dans l'ordre, avant tout le reste (priorité maximale).
pub async fn ecrit(mut s: SendStream, mut file: mpsc::Receiver<Bytes>) -> Result<()> {
    s.set_priority(i32::MAX)?;
    while let Some(b) = file.recv().await {
        s.write_chunk(b).await?;
    }
    Ok(())
}

/// Limite le nombre de messages par seconde : au-delà, on lit moins vite et c'est l'autre qui attend.
pub struct Cadence {
    pas: Duration,
    avance: Duration,
    prochain: Instant,
}

impl Cadence {
    pub fn new(par_seconde: u32, rafale: u32) -> Self {
        let pas = Duration::from_secs(1) / par_seconde;
        Cadence { pas, avance: pas * rafale, prochain: Instant::now() }
    }

    pub async fn passe(&mut self) {
        let t = Instant::now();
        self.prochain = self.prochain.max(t) + self.pas;
        if self.prochain > t + self.avance {
            sleep_until(self.prochain - self.avance).await;
        }
    }
}
