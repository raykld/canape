use std::collections::{BTreeMap, HashSet, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use bytes::Bytes;
use iroh::Endpoint;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendDatagramError, SendStream};
use serde_json::Value;
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, sleep_until, timeout};

use crate::controle::{self, BONJOUR_MAX, Cadence, Message, TAILLE_MAX};
use crate::freins::{Freins, GUICHET};
use crate::invitation::{Invitation, nouveau_code};
use crate::manette::{Reception, Suite};
use crate::transport::{self, Banc};
use crate::{ALPN_MAJ, DeInvite, FIN, Lien, REFUS, Reglages, SON, VERSION, VIRE, secours, verrou, video};

const RESERVE: &str = "Ce canapé est réservé aux potes enregistrés.";
/// Temps laissé à un inconnu pour se connecter et donner son code.
const BONJOUR: Duration = Duration::from_secs(5);
/// 64 Ko toutes les 80 ms : 6,5 Mb/s, soit une vingtaine de secondes en tout.
const MAJ_MORCEAU: usize = 64 << 10;
const MAJ_PAS: Duration = Duration::from_millis(80);
/// Inconnus à la porte en même temps. Au-delà, le plus ancien qui n'a encore rien dit est mis dehors.
const PORTE_MAX: usize = 32;

/// La partie de l'hôte. Lâcher le dernier clone ferme tout.
#[derive(Clone)]
pub struct Hote(Arc<Garde>);

struct Garde(Arc<Partie>);

struct Partie {
    prise: Endpoint,
    code: String,
    max: usize,
    local: bool,
    invites: Mutex<BTreeMap<u32, Arc<Place>>>,
    prochain: AtomicU32,
    sortie: mpsc::Sender<DeInvite>,
    freins: Mutex<Freins<iroh::PublicKey>>,
    freins_web: Mutex<Freins<String>>,
    /// personne d'autre que les potes enregistres
    amis_seuls: AtomicBool,
    guichet: tokio::sync::Mutex<()>,
    amis: Mutex<HashSet<String>>,
    /// La version à donner à ceux qui en ont une plus vieille.
    maj: Mutex<Option<Bytes>>,
    donne: tokio::sync::Semaphore,
}

/// Un invité accepté.
struct Place {
    conn: Connection,
    nom: String,
    json: mpsc::Sender<Bytes>,
    video: Arc<video::File>,
}

/// Quelqu'un à la porte, qui vient de se présenter.
struct Inconnu {
    conn: Connection,
    envoi: SendStream,
    lecture: RecvStream,
    nom: String,
    code: String,
    version: u64,
    appli: String,
}

impl Hote {
    pub async fn demarre(r: Reglages) -> Result<(Hote, mpsc::Receiver<DeInvite>)> {
        let cle = r.cle;
        Self::demarre_banc(r, Banc { cle, ..Banc::default() }).await
    }

    #[doc(hidden)]
    pub async fn demarre_banc(r: Reglages, banc: Banc) -> Result<(Hote, mpsc::Receiver<DeInvite>)> {
        let prise = transport::prise(true, r.local_seulement, &banc).await?;
        if !r.local_seulement {
            // le relais le plus proche va dans l'invitation ; sans internet, tant pis, elle marche en wifi
            // (3,1 s mesurées quand l'UDP est bloqué : iroh attend 3 s ses sondes avant de choisir)
            let _ = timeout(Duration::from_millis(3500), prise.online()).await;
        }
        let (sortie, recu) = mpsc::channel(1024);
        let p = Arc::new(Partie {
            prise,
            code: nouveau_code(),
            max: r.max_invites,
            local: r.local_seulement,
            invites: Default::default(),
            prochain: AtomicU32::new(1),
            sortie,
            freins: Default::default(),
            freins_web: Default::default(),
            amis_seuls: Default::default(),
            guichet: Default::default(),
            amis: Mutex::new(r.amis.into_iter().collect()),
            maj: Default::default(),
            donne: tokio::sync::Semaphore::new(2),
        });
        tokio::spawn(p.clone().porte());
        Ok((Hote(Arc::new(Garde(p))), recu))
    }

    /// Un pote enregistré entre sans code ; oublié, il lui en faut un.
    pub fn ami(&self, qui: &str, oui: bool) {
        let mut a = verrou(&self.0.0.amis);
        if oui { a.insert(qui.to_string()); } else { a.remove(qui); }
    }

    pub fn amis_seuls(&self, oui: bool) {
        self.0.0.amis_seuls.store(oui, Ordering::Relaxed);
    }

    /// Le code donne par quelqu'un qui vient par le web. `qui` est son adresse : memes freins que pour les autres.
    pub async fn code_web(&self, qui: &str, code: &str) -> Result<(), &'static str> {
        let p = &self.0.0;
        if p.amis_seuls.load(Ordering::Relaxed) {
            return Err(RESERVE);
        }
        // en IPv6, chacun a des milliards d'adresses : on compte par maison
        let qui = match qui.parse::<std::net::Ipv6Addr>() {
            Ok(a) => format!("{:x?}", &a.segments()[..4]),
            _ => qui.to_string(),
        };
        let Ok(_tour) = timeout(Duration::from_secs(20), p.guichet.lock()).await else { return Err("Il y a foule à la porte, réessaie dans quelques secondes.") };
        let guichet = {
            let (f, t) = (verrou(&p.freins_web), Instant::now());
            if f.bloque(&qui, t) {
                return Err("Trop d'essais, attends une minute.");
            }
            f.guichet(t)
        };
        if guichet {
            sleep(GUICHET).await;
        }
        let bon: bool = code.trim().to_ascii_uppercase().as_bytes().ct_eq(p.code.as_bytes()).into();
        if !bon {
            verrou(&p.freins_web).rate(qui, Instant::now());
            return Err("Mauvais code.");
        }
        verrou(&p.freins_web).oublie(&qui);
        Ok(())
    }

    /// Le programme à donner aux invités qui le demandent.
    pub fn propose(&self, exe: Bytes) {
        *verrou(&self.0.0.maj) = Some(exe);
    }

    pub fn code(&self) -> String {
        self.0.0.code.clone()
    }

    pub fn invitation(&self) -> String {
        let p = &self.0.0;
        let adresse = p.prise.addr();
        let port = self.port();
        let mut ips: Vec<Ipv4Addr> = adresse.ip_addrs().filter_map(|a| match a {
            // pas l'adresse publique : le relais s'en occupe, et elle n'a pas à se balader dans Discord
            SocketAddr::V4(a) if a.port() == port && sert(a.ip(), p.local) => Some(*a.ip()),
            _ => None,
        }).collect();
        if p.local && !ips.contains(&Ipv4Addr::LOCALHOST) {
            ips.insert(0, Ipv4Addr::LOCALHOST);
        }
        ips.truncate(if p.local { crate::invitation::ADRESSES_MAX } else { 3 });
        let relais = adresse.relay_urls().next().cloned();
        Invitation { id: p.prise.id(), code: p.code.clone(), relais, port, ips }.texte()
    }

    #[doc(hidden)]
    pub fn port(&self) -> u16 {
        self.0.0.prise.bound_sockets().iter().find(|a| a.is_ipv4()).map_or(0, |a| a.port())
    }

    pub fn json(&self, id: u32, v: &Value) {
        if let Some(i) = self.0.0.invite(id)
            && i.json.try_send(controle::emballe(&Message::Json { v: v.clone() })).is_err()
        {
            i.conn.close(VIRE.into(), "Ta connexion ne suit plus.".as_bytes());
        }
    }

    pub fn video(&self, id: u32, _cle: bool, morceau: Bytes) {
        // l'entête dit déjà si c'est une image clé
        if let Some(i) = self.0.0.invite(id)
            && i.video.pousse(morceau)
        {
            let _ = self.0.0.sortie.try_send(DeInvite::ImageCle { id });
        }
    }

    pub fn son(&self, id: u32, morceau: Bytes) {
        if morceau.first() != Some(&SON) {
            return;
        }
        if let Some(i) = self.0.0.invite(id)
            && let Err(SendDatagramError::TooLarge) = i.conn.send_datagram(morceau.clone())
        {
            i.video.pousse_son(morceau);
        }
    }

    pub fn lien(&self, id: u32) -> Option<Lien> {
        let i = self.0.0.invite(id)?;
        let (rtt_ms, direct) = transport::route(&i.conn);
        let (mbps, retard_ms, sature) = i.video.mesures();
        Some(Lien { rtt_ms, direct, mbps, retard_ms, sature })
    }

    pub fn vire(&self, id: u32, raison: &str) {
        if let Some(i) = self.0.0.invite(id) {
            i.conn.close(VIRE.into(), raison.as_bytes());
        }
    }

    pub async fn ferme(&self) {
        self.0.0.dit_au_revoir();
        // laisse le temps aux invités de recevoir la nouvelle, sans attendre celui qui ne répond plus
        let _ = timeout(Duration::from_secs(3), self.0.0.prise.close()).await;
    }
}

impl Drop for Garde {
    fn drop(&mut self) {
        self.0.dit_au_revoir();
        let p = self.0.clone();
        if let Ok(r) = tokio::runtime::Handle::try_current()
            && !p.prise.is_closed()
        {
            r.spawn(async move { p.prise.close().await });
        }
    }
}

/// Adresses utiles à quelqu'un du même réseau (ou du même Tailscale).
fn sert(ip: &Ipv4Addr, local: bool) -> bool {
    let tailscale = ip.octets()[0] == 100 && ip.octets()[1] & 0xC0 == 64;
    ip.is_private() || tailscale || (local && !ip.is_link_local())
}

impl Partie {
    fn invite(&self, id: u32) -> Option<Arc<Place>> {
        verrou(&self.invites).get(&id).cloned()
    }

    fn dit_au_revoir(&self) {
        for i in verrou(&self.invites).values() {
            i.conn.close(FIN.into(), "L'hôte a arrêté la partie.".as_bytes());
        }
    }

    /// Fait entrer les gens. Un inconnu qui ne dit rien, ment ou inonde ne gêne que lui.
    async fn porte(self: Arc<Self>) {
        let mut inconnus = JoinSet::new();
        let mut muets: VecDeque<AbortHandle> = VecDeque::new();
        let mut presentes = JoinSet::new();
        loop {
            tokio::select! {
                arrive = self.prise.accept() => {
                    let Some(arrive) = arrive else { break };
                    muets.retain(|m| !m.is_finished());
                    if muets.len() >= PORTE_MAX && let Some(m) = muets.pop_front() {
                        m.abort();
                    }
                    muets.push_back(inconnus.spawn(timeout(BONJOUR, self.clone().bonjour(arrive))));
                }
                Some(r) = inconnus.join_next() => match r {
                    Ok(Ok(Ok(i))) if presentes.len() < PORTE_MAX => { presentes.spawn(self.clone().entre(i)); }
                    Ok(Ok(Ok(i))) => i.conn.close(REFUS.into(), "Il y a foule à la porte, réessaie dans quelques secondes.".as_bytes()),
                    Ok(Ok(Err(e))) => tracing::debug!("inconnu refusé : {e:#}"),
                    _ => tracing::debug!("inconnu trop lent"),
                },
                Some(_) = presentes.join_next() => {}
            }
        }
    }

    /// Vérifie le code et donne une place.
    async fn entre(self: Arc<Self>, i: Inconnu) {
        let refuse = |texte: &str| i.conn.close(REFUS.into(), texte.as_bytes());
        if i.version != VERSION {
            return refuse("Vous n'avez pas la même version de Canapé : prenez tous la dernière.");
        }
        let id = i.conn.remote_id();
        // l'identité est prouvée par le chiffrement : un pote enregistré n'a pas besoin de code
        let ami = verrou(&self.amis).contains(&id.to_string());
        if !ami && self.amis_seuls.load(Ordering::Relaxed) {
            return refuse(RESERVE);
        }
        if !ami {
            let _tour = self.guichet.lock().await;
            if i.conn.close_reason().is_some() {
                return;
            }
            let guichet = {
                let (f, t) = (verrou(&self.freins), Instant::now());
                if f.bloque(&id, t) {
                    return refuse("Trop d'essais, attends une minute.");
                }
                f.guichet(t)
            };
            if guichet {
                sleep(GUICHET).await;
            }
            let bon: bool = i.code.trim().to_ascii_uppercase().as_bytes().ct_eq(self.code.as_bytes()).into();
            if !bon {
                verrou(&self.freins).rate(id, Instant::now());
                return refuse("Mauvais code.");
            }
            verrou(&self.freins).oublie(&id);
        }
        let qui = id.to_string();
        let (json, a_ecrire) = mpsc::channel(2048);
        let _ = json.try_send(controle::emballe(&Message::Entre));
        let (video, images) = video::File::new();
        let (id, place) = {
            let mut invites = verrou(&self.invites);
            if invites.len() >= self.max {
                return refuse(&format!("C'est complet ({} max).", self.max));
            }
            let id = self.prochain.fetch_add(1, Ordering::Relaxed);
            let nom = nom_libre(&i.nom, id, invites.values().map(|p| p.nom.as_str()));
            let place = Arc::new(Place { conn: i.conn.clone(), nom, json, video });
            invites.insert(id, place.clone());
            (id, place)
        };
        tokio::spawn(async move {
            let repare = crate::numero(&i.appli).is_some_and(|v| v >= secours::DEPUIS);
            let arrive = DeInvite::Arrive { id, nom: place.nom.clone(), qui, ami, appli: i.appli };
            if self.sortie.send(arrive).await.is_ok() {
                let fin = tokio::select! {
                    _ = place.conn.closed() => Ok(()),
                    r = controle::ecrit(i.envoi, a_ecrire) => r,
                    r = self.ecoute(id, i.lecture) => r,
                    r = self.manettes(id, &place.conn) => r,
                    r = video::envoie(&place.conn, &place.video, repare, images, || {
                        let _ = self.sortie.try_send(DeInvite::ImageCle { id });
                    }) => r,
                };
                if let Err(e) = fin {
                    tracing::debug!("invité {id} : {e:#}");
                }
            }
            place.conn.close(VIRE.into(), "Connexion coupée par l'hôte.".as_bytes()); // sans effet si déjà fermée
            verrou(&self.invites).remove(&id);
            let _ = self.sortie.send(DeInvite::Parti { id }).await;
        });
    }

    /// Clavier, souris, qualité voulue : dans l'ordre, sans rien perdre.
    async fn ecoute(&self, id: u32, mut lecture: RecvStream) -> Result<()> {
        let mut cadence = Cadence::new(4000, 2000); // une souris à 1000 Hz passe large
        let mut cle: Option<Instant> = None;
        loop {
            let m = controle::lit(&mut lecture, TAILLE_MAX).await?;
            cadence.passe().await;
            let e = match m {
                Some(Message::Json { v }) => DeInvite::Json { id, v },
                Some(Message::ImageCle) if cle.is_none_or(|t| t.elapsed() > Duration::from_millis(250)) => {
                    cle = Some(Instant::now());
                    DeInvite::ImageCle { id }
                }
                _ => continue,
            };
            self.sortie.send(e).await?;
        }
    }

    async fn manettes(&self, id: u32, conn: &Connection) -> Result<()> {
        let mut r = Reception::default();
        loop {
            let attends = loop {
                match r.suivant(Instant::now()) {
                    Suite::Etat(e) => self.sortie.send(DeInvite::Manette { id, v: e.json() }).await?,
                    Suite::Attends(t) => break Some(t),
                    Suite::Rien => break None,
                }
            };
            tokio::select! {
                d = conn.read_datagram() => if let Some(vu) = r.recoit(&d?) {
                    let _ = conn.send_datagram(vu); // perdu ? l'invité renverra, et on reconfirmera
                },
                _ = sleep_until(attends.unwrap_or_else(Instant::now).into()), if attends.is_some() => {}
            }
        }
    }
}

impl Partie {
    /// Poignée de main, puis le premier message.
    async fn bonjour(self: Arc<Self>, arrive: Incoming) -> Result<Inconnu> {
        let conn = arrive.accept()?.await.map_err(|e| anyhow!("{e:#}"))?;
        if conn.alpn() == ALPN_MAJ {
            tokio::spawn(self.donne_maj(conn));
            bail!("il vient chercher la mise à jour");
        }
        let (envoi, mut lecture) = conn.accept_bi().await?;
        match controle::lit(&mut lecture, BONJOUR_MAX).await {
            Ok(Some(Message::Bonjour { version, nom, code, appli })) => {
                let appli = appli.chars().filter(|c| c.is_ascii_digit() || *c == '.').take(16).collect();
                Ok(Inconnu { conn, envoi, lecture, nom, code, version, appli })
            }
            r => {
                conn.close(REFUS.into(), "Message illisible.".as_bytes());
                bail!("bonjour illisible : {r:?}")
            }
        }
    }

    /// Donne notre version à quelqu'un qui est assis, sans prendre toute la connexion : la partie continue.
    async fn donne_maj(self: Arc<Self>, conn: Connection) {
        let id = conn.remote_id();
        let assis = verrou(&self.invites).values().any(|p| p.conn.remote_id() == id);
        let exe = verrou(&self.maj).clone();
        let r = async {
            let (Some(exe), true) = (exe, assis) else { bail!("rien pour lui") };
            let _tour = self.donne.acquire().await?;
            let (mut envoi, _lecture) = timeout(BONJOUR, conn.accept_bi()).await??;
            envoi.write_all(&(exe.len() as u32).to_le_bytes()).await?;
            let mut tic = tokio::time::interval(MAJ_PAS);
            for i in (0..exe.len()).step_by(MAJ_MORCEAU) {
                tic.tick().await;
                timeout(Duration::from_secs(30), envoi.write_chunk(exe.slice(i..exe.len().min(i + MAJ_MORCEAU)))).await??;
            }
            envoi.finish()?;
            let _ = timeout(Duration::from_secs(30), conn.closed()).await;
            anyhow::Ok(())
        };
        if let Err(e) = r.await {
            tracing::debug!("mise à jour pas donnée : {e:#}");
        }
        conn.close(FIN.into(), b"");
    }
}

/// 20 caractères, sans caractères de contrôle ni ceux qui changent le sens du texte ou ne se voient pas.
fn nettoie_nom(nom: &str) -> String {
    let invisible = |c: char| c.is_control()
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let net: String = nom.chars().take(200).map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !invisible(*c)).collect();
    let net = net.split(' ').filter(|m| !m.is_empty()).collect::<Vec<_>>().join(" ");
    net.chars().take(20).collect::<String>().trim_end().to_string()
}

fn nom_libre<'a>(nom: &str, id: u32, pris: impl Iterator<Item = &'a str>) -> String {
    let pris: Vec<String> = pris.map(str::to_lowercase).collect();
    let base = Some(nettoie_nom(nom)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Joueur {id}"));
    let mut nom = base.clone();
    for i in 2.. {
        if !pris.contains(&nom.to_lowercase()) {
            break;
        }
        let fin = format!(" {i}");
        nom = base.chars().take(20 - fin.len()).collect::<String>().trim_end().to_string() + &fin;
    }
    nom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_noms() {
        assert_eq!(nettoie_nom("  Léa \n\t le  chat\u{202e}\u{7} "), "Léa le chat");
        assert_eq!(nettoie_nom(&"é".repeat(500)).chars().count(), 20);
        assert_eq!(nettoie_nom("\u{200b}\u{feff}\r\n"), "");
        assert_eq!(nom_libre("Tom", 7, ["tom", "Tom 2"].into_iter()), "Tom 3");
        assert_eq!(nom_libre("", 7, [].into_iter()), "Joueur 7");
        assert_eq!(nom_libre(&"x".repeat(30), 1, ["x".repeat(20).as_str()].into_iter()), "x".repeat(18) + " 2");
    }
}
