use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bytes::Bytes;
use iroh::endpoint::{
    ApplicationClose, ConnectError, ConnectingError, Connection, ConnectionError, ReadError, RecvStream,
    TransportErrorCode,
};
use iroh::{Endpoint, EndpointAddr};
use serde_json::Value;
use tokio::sync::{Notify, mpsc};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, sleep_until, timeout_at};

use crate::controle::{self, Message, TAILLE_MAX};
use crate::invitation::Invitation;
use crate::manette::{Envoi, Etat};
use crate::transport::{self, Banc};
use crate::video::{Colis, Debit, Remise};
use crate::{ALPN, ALPN_MAJ, MAJ_MAX, DeHote, Entete, FIN, IMAGE_MAX, Lien, MANETTE_VUE, REFUS, SON, VERSION, VIDEO, secours, verrou};
use crate::secours::Recolte;

/// On insiste jusque-là pour joindre l'hôte.
const PATIENCE: Duration = Duration::from_secs(20);
/// Une manette non confirmée est renvoyée à ce rythme (plus lentement si le trajet est long).
const RENVOI: Duration = Duration::from_millis(20);
/// Quand l'hôte annule des images, il demande lui-même une image clé : on ne s'en mêle que si ça traîne.
const TRAINE: Duration = Duration::from_millis(700);
/// Morceaux que l'appli peut laisser attendre (environ 0,6 s de son et d'image) avant qu'on saute des images.
const EN_ATTENTE: usize = 100;

/// La place d'un invité. Lâcher le dernier clone quitte la partie.
#[derive(Clone)]
pub struct Invite(Arc<Garde>);

struct Garde(Arc<Siege>);

struct Siege {
    prise: Endpoint,
    conn: Connection,
    json: mpsc::Sender<Bytes>,
    manette: Mutex<Envoi>,
    renvoi: Notify,
    recu: Mutex<Recu>,
    /// C'est nous qui sommes partis exprès.
    quitte: AtomicBool,
}

#[derive(Default)]
struct Recu {
    debit: Debit,
    /// Plus petit écart vu entre l'horloge de l'hôte et l'arrivée ici (µs), sur les 10 à 20 dernières secondes.
    ecart: Option<(Instant, i64, i64)>,
    retard_ms: f32,
    souci: Option<Instant>,
}

impl Invite {
    /// Accepte l'invitation même entourée de texte. Échoue si elle est abîmée ou si l'hôte est injoignable ;
    /// la réponse au code (`Entre` ou `Refuse`) arrive par le canal.
    pub async fn rejoint(invitation: &str, nom: &str, local_seulement: bool) -> Result<(Invite, mpsc::Receiver<DeHote>)> {
        Self::rejoint_banc(invitation, nom, local_seulement, Banc::default(), "").await
    }

    /// Pareil, avec une identité qui reste (l'hôte peut alors nous enregistrer) et la version de notre appli.
    /// `connu` : l'invitation date d'une autre partie, seule l'identité de l'hôte est encore bonne.
    pub async fn rejoint_en(invitation: &str, nom: &str, local_seulement: bool, cle: [u8; 32], appli: &str, connu: bool)
                            -> Result<(Invite, mpsc::Receiver<DeHote>)> {
        let banc = Banc { cle: Some(cle), par_identite: connu && !local_seulement, ..Banc::default() };
        Self::rejoint_banc(invitation, nom, local_seulement, banc, appli).await
    }

    /// La version de l'hôte, en entier et pas encore vérifiée. `avance` : octets reçus et total.
    pub async fn telecharge(&self, avance: impl Fn(usize, usize)) -> Result<Vec<u8>> {
        let s = &self.0.0;
        let conn = s.prise.connect(EndpointAddr::new(s.conn.remote_id()), ALPN_MAJ).await?;
        let (mut envoi, mut lecture) = conn.open_bi().await?;
        envoi.write_all(b"maj").await?;
        envoi.finish()?;
        let mut n = [0; 4];
        lecture.read_exact(&mut n).await?;
        let n = u32::from_le_bytes(n) as usize;
        if n > MAJ_MAX {
            bail!("mise à jour trop grosse");
        }
        let mut tout = vec![0; n];
        for (i, m) in tout.chunks_mut(256 << 10).enumerate() {
            tokio::time::timeout(Duration::from_secs(30), lecture.read_exact(m)).await??;
            avance(i * (256 << 10) + m.len(), n);
        }
        conn.close(FIN.into(), b"");
        Ok(tout)
    }

    #[doc(hidden)]
    pub async fn rejoint_banc(invitation: &str, nom: &str, local_seulement: bool, banc: Banc, appli: &str) -> Result<(Invite, mpsc::Receiver<DeHote>)> {
        let i = Invitation::lit(invitation)?;
        let prise = transport::prise(false, local_seulement, &banc).await?;
        let adresse = match banc.passe_par {
            Some(a) => EndpointAddr::new(i.id).with_ip_addr(a),
            None if banc.par_identite => EndpointAddr::new(i.id),
            None => i.adresse(),
        };
        let ouvre = async {
            let conn = appelle(&prise, adresse).await?;
            let flux = conn.open_bi().await?;
            Ok((conn, flux))
        };
        let (conn, (envoi, lecture)) = match ouvre.await {
            Ok(c) => c,
            Err(e) => {
                tokio::spawn(async move { prise.close().await });
                return Err(e);
            }
        };
        let (json, a_ecrire) = mpsc::channel(8192);
        let _ = json.try_send(controle::emballe(&Message::Bonjour {
            version: VERSION,
            nom: nom.chars().take(60).collect(),
            code: i.code,
            appli: banc.cle.map_or(String::new(), |_| appli.to_string()),
        }));
        let (sortie, recu) = mpsc::channel(1024);
        let s = Arc::new(Siege { prise, conn, json, manette: Default::default(), renvoi: Notify::new(), recu: Default::default(), quitte: false.into() });
        tokio::spawn(s.clone().vie(envoi, a_ecrire, lecture, sortie));
        Ok((Invite(Arc::new(Garde(s))), recu))
    }

    pub fn json(&self, v: &Value) {
        self.0.0.ecrit(&Message::Json { v: v.clone() });
    }

    pub fn manette(&self, v: &Value) {
        let Some(e) = Etat::lit(v) else { return };
        let s = &self.0.0;
        if let Some(p) = verrou(&s.manette).nouveau(e) {
            let _ = s.conn.send_datagram(p);
            s.renvoi.notify_one();
        }
    }

    pub fn image_cle(&self) {
        self.0.0.ecrit(&Message::ImageCle);
    }

    pub fn lien(&self) -> Option<Lien> {
        let s = &self.0.0;
        if s.conn.close_reason().is_some() {
            return None;
        }
        let (rtt_ms, direct) = transport::route(&s.conn);
        let (r, t) = (verrou(&s.recu), Instant::now());
        let sature = r.souci.is_some_and(|s| t - s < Duration::from_secs(2));
        Some(Lien { rtt_ms, direct, mbps: r.debit.mbps(t), retard_ms: r.retard_ms, sature })
    }

    pub async fn ferme(&self) {
        self.0.0.part();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.0.0.prise.close()).await;
    }
}

impl Drop for Garde {
    fn drop(&mut self) {
        self.0.part();
    }
}

/// Appelle l'hôte, et insiste un peu : le relais ou l'annuaire peuvent mettre quelques secondes à répondre.
async fn appelle(prise: &Endpoint, adresse: EndpointAddr) -> Result<Connection> {
    let limite = tokio::time::Instant::now() + PATIENCE;
    loop {
        match timeout_at(limite, prise.connect(adresse.clone(), ALPN)).await {
            Ok(Ok(c)) => return Ok(c),
            Ok(Err(e)) if autre_version(&e) => bail!("Vous n'avez pas la même version de Canapé : prenez tous la dernière."),
            Ok(Err(e)) => tracing::debug!("hôte pas joint : {e:#}"),
            Err(_) => {}
        }
        if tokio::time::Instant::now() + Duration::from_millis(500) >= limite {
            bail!("Impossible de joindre l'hôte. Sa partie est-elle ouverte, et est-ce bien sa dernière invitation ?");
        }
        sleep(Duration::from_millis(500)).await;
    }
}

/// L'hôte est là mais ne connaît pas notre protocole (alerte TLS 120, « no_application_protocol »).
fn autre_version(e: &ConnectError) -> bool {
    let e = match e {
        ConnectError::Connecting { source: ConnectingError::ConnectionError { source, .. }, .. } => source,
        ConnectError::Connection { source, .. } => source,
        _ => return false,
    };
    matches!(e, ConnectionError::ConnectionClosed(c) if c.error_code == TransportErrorCode::crypto(120))
}

impl Siege {
    fn part(&self) {
        self.quitte.store(true, Relaxed);
        self.conn.close(FIN.into(), b"");
    }

    /// Perdre un message voudrait dire une touche coincée : si rien ne part plus, autant couper.
    fn ecrit(&self, m: &Message) {
        if self.json.try_send(controle::emballe(m)).is_err() {
            self.conn.close(FIN.into(), b"");
        }
    }

    async fn vie(self: Arc<Self>, envoi: iroh::endpoint::SendStream, a_ecrire: mpsc::Receiver<Bytes>,
                 lecture: RecvStream, sortie: mpsc::Sender<DeHote>) {
        let (son, sons) = mpsc::unbounded_channel();
        let fin = tokio::select! {
            _ = self.conn.closed() => Ok(()),
            r = controle::ecrit(envoi, a_ecrire) => r,
            r = self.ecoute(lecture, &sortie) => r,
            r = self.datagrammes(&son) => r,
            r = self.images(&son, &sortie) => r,
            r = remet_le_son(sons, &sortie) => r,
            r = self.renvoie_les_manettes() => r,
        };
        if let Err(e) = fin {
            tracing::debug!("liaison coupée : {e:#}");
        }
        let raison = self.conn.close_reason(); // avant de fermer, sinon on lirait notre propre fermeture
        self.conn.close(FIN.into(), b"");
        let fin = match raison {
            _ if self.quitte.load(Relaxed) => None,
            Some(ConnectionError::ApplicationClosed(ApplicationClose { error_code, reason })) => {
                let texte: String = String::from_utf8_lossy(&reason).chars().filter(|c| !c.is_control()).take(200).collect();
                Some(if error_code == REFUS.into() {
                    DeHote::Refuse(texte)
                } else {
                    DeHote::Coupe(if texte.is_empty() { "L'hôte a coupé la connexion.".into() } else { texte })
                })
            }
            _ => Some(DeHote::Coupe("La connexion avec l'hôte est perdue.".into())),
        };
        if let Some(f) = fin {
            let _ = sortie.send(f).await;
        }
        drop(sortie);
        self.prise.close().await;
    }

    async fn ecoute(&self, mut lecture: RecvStream, sortie: &mpsc::Sender<DeHote>) -> Result<()> {
        loop {
            match controle::lit(&mut lecture, TAILLE_MAX).await? {
                Some(Message::Entre) => sortie.send(DeHote::Entre).await?,
                Some(Message::Json { v }) => sortie.send(DeHote::Json(v)).await?,
                _ => {}
            }
        }
    }

    async fn datagrammes(&self, son: &mpsc::UnboundedSender<Bytes>) -> Result<()> {
        loop {
            let d = self.conn.read_datagram().await?;
            match d.first() {
                Some(&SON) => son.send(d)?,
                Some(&MANETTE_VUE) => verrou(&self.manette).confirme(&d),
                _ => {}
            }
        }
    }

    async fn renvoie_les_manettes(&self) -> Result<()> {
        loop {
            self.renvoi.notified().await;
            loop {
                let trajet = Duration::from_secs_f32(transport::route(&self.conn).0 / 1000.);
                sleep((trajet * 5 / 4).clamp(RENVOI, 2 * RENVOI)).await;
                let Some(p) = verrou(&self.manette).paquet() else { break };
                let _ = self.conn.send_datagram(p);
            }
        }
    }

    /// Lit les flux vidéo, tous en même temps, et livre les images dans l'ordre.
    async fn images(&self, son: &mpsc::UnboundedSender<Bytes>, sortie: &mpsc::Sender<DeHote>) -> Result<()> {
        let mut lectures = JoinSet::new();
        let mut en_cours: BTreeMap<u64, AbortHandle> = BTreeMap::new();
        let mut remise = Remise::default();
        loop {
            // une image manque : quand faudra-t-il réclamer une image clé ?
            let reclame = remise.manque.map(|(t, vite)| if vite { t } else { t + TRAINE });
            let (num, colis) = tokio::select! {
                flux = self.conn.accept_uni() => {
                    let flux = flux?;
                    let num = flux.id().index();
                    en_cours.insert(num, lectures.spawn(lit_un_flux(flux, num)));
                    continue;
                }
                Some(r) = lectures.join_next() => match r {
                    Ok((num, Ok(d))) => match Entete::lit(&d) {
                        Some(e) => {
                            self.note(&e, d.len());
                            (num, Colis::Image(e, d))
                        }
                        None if d.first() == Some(&SON) => {
                            son.send(d)?;
                            (num, Colis::Autre)
                        }
                        None => (num, if d.first() == Some(&VIDEO) { Colis::Perdu { annule: false } } else { Colis::Autre }),
                    },
                    Ok((num, Err(annule))) => (num, Colis::Perdu { annule }),
                    Err(_) => continue, // on l'a abandonné nous-mêmes
                },
                _ = sleep_until(reclame.unwrap_or_else(Instant::now).into()), if reclame.is_some() => {
                    self.ecrit(&Message::ImageCle);
                    remise.manque = Some((Instant::now() + Duration::from_secs(1), true)); // et on redemandera
                    verrou(&self.recu).souci = Some(Instant::now());
                    continue;
                }
            };
            en_cours.remove(&num);
            let (images, regle) = remise.range(num, colis);
            for d in images {
                if sortie.max_capacity() - sortie.capacity() > EN_ATTENTE || sortie.try_send(DeHote::Video(d)).is_err() {
                    if sortie.is_closed() {
                        bail!("plus personne n'écoute");
                    }
                    remise.casse(false); // l'appli est à la traîne : on repartira sur une image clé
                    break;
                }
            }
            // les flux d'avant l'image clé ne servent plus : on dit à l'hôte d'arrêter de les envoyer
            let reste = en_cours.split_off(&regle);
            std::mem::replace(&mut en_cours, reste).into_values().for_each(|a| a.abort());
        }
    }

    /// Mesure le débit, et le retard : l'écart entre l'heure de l'image chez l'hôte et son arrivée ici, moins
    /// le plus petit écart vu.
    fn note(&self, e: &Entete, octets: usize) {
        let (rtt_ms, _) = transport::route(&self.conn);
        let (mut r, t) = (verrou(&self.recu), Instant::now());
        r.debit.ajoute(t, octets);
        let ici = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64);
        let ecart = ici.wrapping_sub(e.pts_us as i64);
        let (debut, avant, min) = r.ecart.get_or_insert((t, ecart, ecart));
        *min = (*min).min(ecart);
        if t - *debut > Duration::from_secs(10) {
            (*debut, *avant, *min) = (t, *min, ecart);
        }
        let retard = ecart.saturating_sub((*avant).min(*min)).clamp(0, 10_000_000) as f32 / 1000.;
        r.retard_ms += (retard - r.retard_ms) * 0.15;
        if r.retard_ms > 100. + rtt_ms {
            r.souci = Some(t);
        }
    }
}

/// `Err(true)` : annulé par l'hôte.
async fn lit_un_flux(f: RecvStream, num: u64) -> (u64, Result<Bytes, bool>) {
    let (mut f, mut recolte) = (f.into_unordered(), Recolte::default());
    loop {
        match f.read_chunk(usize::MAX).await {
            Ok(Some(c)) if c.offset.saturating_add(c.bytes.len() as u64) > 2 * IMAGE_MAX as u64 => return (num, Err(false)),
            Ok(Some(c)) => if let Some(image) = recolte.range(c.offset, &c.bytes) {
                let _ = f.stop(secours::DEJA.into());
                return (num, Ok(image));
            },
            Ok(None) => return (num, Ok(recolte.fini())),
            Err(e) => return (num, Err(matches!(e, ReadError::Reset(_)))),
        }
    }
}

/// Remet le son dans l'ordre. Un paquet en retard est attendu 15 ms, pas plus : mieux vaut un petit trou.
async fn remet_le_son(mut sons: mpsc::UnboundedReceiver<Bytes>, sortie: &mpsc::Sender<DeHote>) -> Result<()> {
    const ATTENTE: Duration = Duration::from_millis(15);
    let mut gardes: BTreeMap<u32, (Instant, Bytes)> = BTreeMap::new();
    let mut attendu: Option<u32> = None;
    loop {
        let limite = gardes.values().map(|(t, _)| *t + ATTENTE).min();
        tokio::select! {
            d = sons.recv() => {
                let Some(d) = d else { return Ok(()) };
                let Some(seq) = d.get(4..8).filter(|_| d.len() > 16).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) else { continue };
                let a = attendu.unwrap_or(seq);
                if seq < a && a - seq < 500 {
                    continue; // trop tard, ou en double
                }
                if seq < a || seq - a > 500 {
                    gardes.clear(); // le son a redémarré chez l'hôte
                    attendu = Some(seq);
                }
                attendu.get_or_insert(seq);
                gardes.insert(seq, (Instant::now(), d));
            }
            _ = sleep_until(limite.unwrap_or_else(Instant::now).into()), if limite.is_some() => {
                attendu = gardes.keys().next().copied(); // on saute le trou
            }
        }
        if gardes.len() > 4 {
            attendu = gardes.keys().next().copied();
        }
        while let Some((_, d)) = attendu.and_then(|a| gardes.remove(&a)) {
            attendu = attendu.map(|a| a.wrapping_add(1));
            let _ = sortie.try_send(DeHote::Son(d)); // appli à la traîne : un trou dans le son, c'est tout
        }
    }
}
