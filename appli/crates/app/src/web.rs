//! Les potes sans Canape.exe : ils ouvrent un lien dans leur navigateur et recoivent le meme flux que les autres.
//! Le lien (un tunnel Cloudflare, qui change a chaque fois) ne sert qu'a la page et a se trouver : l'image, le son et les
//! manettes passent ensuite en WebRTC, en direct entre les deux PC. Ce serveur-la ne connait que la page des invites :
//! rien de ce qui commande le canape n'est joignable par le lien.
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, UdpSocket as Sonde};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bytes::Bytes;
use canape_net::{DeInvite, Hote, Lien};
use serde_json::{Value, json};
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// Les numeros des invites web commencent ici : on sait a qui on parle sans rien chercher.
pub const PREMIER: u32 = 1 << 30;
const STUN: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];
const MAX: usize = 8;
const ARRIVEE: Duration = Duration::from_secs(20);
const COUPURE: Duration = Duration::from_secs(8);
const MESURE: Duration = Duration::from_millis(500);

fn verrou<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum Ordre {
    Json(String),
    Video { cle: bool, pts: u64, data: Bytes },
    Son { pts: u64, data: Bytes },
    Fin(String),
}

struct Poste {
    tx: mpsc::UnboundedSender<Ordre>,
    lien: Mutex<Lien>,
    /// bit/s que l'encodeur produit pour lui
    envoi: AtomicU32,
    /// octets confies a sa tache et pas encore lus
    file: AtomicU64,
}

/// Le lien public. Le lacher arrete cloudflared et la page.
struct Tunnel {
    _programme: Option<tokio::process::Child>,
    page: tokio::task::AbortHandle,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.page.abort();
    }
}

#[derive(Clone)]
pub struct Web(Arc<Coeur>);
struct Coeur {
    net: Hote,
    local: bool,
    postes: Mutex<HashMap<u32, Arc<Poste>>>,
    prochain: AtomicU32,
    sortie: mpsc::Sender<DeInvite>,
    /// la seule adresse a laquelle on repond, « nom » ou « nom:port »
    adresse: Mutex<String>,
    tunnel: Mutex<Option<Tunnel>>,
    porte: tokio::sync::Semaphore,
}

impl Web {
    pub fn new(net: Hote, local: bool) -> (Web, mpsc::Receiver<DeInvite>) {
        let (sortie, rx) = mpsc::channel(4096);
        (Web(Arc::new(Coeur { net, local, postes: Default::default(), prochain: PREMIER.into(), sortie, adresse: Default::default(),
            tunnel: Mutex::new(None), porte: tokio::sync::Semaphore::new(4) })), rx)
    }

    /// Ouvre la page et rend son adresse. `coupe` est appelee si le tunnel lache ensuite.
    pub async fn ouvre(&self, coupe: impl FnOnce() + Send + 'static) -> Result<String> {
        let prise = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = prise.local_addr()?.port();
        let app = Router::new()
            .route("/", get(async |s, h| fichier(s, h, "text/html; charset=utf-8", page()).await))
            .route("/style.css", get(async |s, h| fichier(s, h, "text/css; charset=utf-8", crate::serveur::CSS.into()).await))
            .route("/app.js", get(async |s, h| fichier(s, h, "text/javascript; charset=utf-8", crate::serveur::JS.into()).await))
            .route("/web.js", get(async |s, h| fichier(s, h, "text/javascript; charset=utf-8", include_str!("../../../ui/web.js").into()).await))
            .route("/offre", post(offre))
            .layer(DefaultBodyLimit::max(64 << 10))
            .with_state(self.clone());
        let page = tokio::spawn(async move { axum::serve(prise, app).await }).abort_handle();
        let mut tunnel = Tunnel { _programme: None, page };
        if self.0.local {
            let a = format!("127.0.0.1:{port}");
            *verrou(&self.0.adresse) = a.clone();
            *verrou(&self.0.tunnel) = Some(tunnel);
            return Ok(format!("http://{a}/"));
        }
        let exe = cloudflared().context("Il manque cloudflared sur ce PC (gratuit, chez toi seulement) : tape « winget install Cloudflare.cloudflared » dans un terminal, puis réessaie.")?;
        let mut p = tokio::process::Command::new(exe)
            .args(["tunnel", "--no-autoupdate", "--url", &format!("http://127.0.0.1:{port}")])
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped())
            .creation_flags(0x0800_0000) // sans fenetre
            .kill_on_drop(true).spawn()?;
        let mut lignes = BufReader::new(p.stderr.take().context("cloudflared muet")?).lines();
        tunnel._programme = Some(p);
        let nom = tokio::time::timeout(Duration::from_secs(30), async {
            let mut nom = None;
            while let Some(l) = lignes.next_line().await? {
                nom = nom.or_else(|| adresse_tunnel(&l));
                if l.contains("Registered tunnel connection") && let Some(n) = nom.take() {
                    return Ok(n);
                }
            }
            bail!("cloudflared s'est arrêté")
        }).await.map_err(|_| anyhow!("Cloudflare ne répond pas"))??;
        // l'adresse met jusqu'a 10 s a exister partout ; ouverte avant, un navigateur la croirait fausse longtemps
        let prete = tokio::time::sleep(Duration::from_secs(12));
        tokio::spawn(async move {
            while let Ok(Some(_)) = lignes.next_line().await {} // il faut le lire, sinon il se bloque
            coupe();
        });
        prete.await;
        *verrou(&self.0.adresse) = nom.clone();
        *verrou(&self.0.tunnel) = Some(tunnel);
        Ok(format!("https://{nom}/"))
    }

    /// Ferme la page ; ceux qui sont deja assis restent.
    pub fn ferme_lien(&self) {
        verrou(&self.0.adresse).clear();
        *verrou(&self.0.tunnel) = None;
    }

    pub fn ferme(&self) {
        self.ferme_lien();
        for p in verrou(&self.0.postes).values() {
            let _ = p.tx.send(Ordre::Fin("L'hôte a arrêté la partie.".into()));
        }
    }

    fn poste(&self, id: u32) -> Option<Arc<Poste>> {
        verrou(&self.0.postes).get(&id).cloned()
    }
}

/// Tous les invites, par l'appli ou par le navigateur.
#[derive(Clone)]
pub struct Reseau {
    pub net: Hote,
    pub web: Web,
}

impl Reseau {
    pub fn json(&self, id: u32, v: &Value) {
        if id < PREMIER { self.net.json(id, v) } else if let Some(p) = self.web.poste(id) { let _ = p.tx.send(Ordre::Json(v.to_string())); }
    }
    /// Les morceaux ont l'entete de CONTRAT.md ; le WebRTC n'en a pas besoin.
    pub fn video(&self, id: u32, cle: bool, m: Bytes) {
        if id < PREMIER { return self.net.video(id, cle, m) }
        if let Some(p) = self.web.poste(id).filter(|p| p.file.load(Relaxed) < 8 << 20) {
            p.file.fetch_add(m.len() as u64, Relaxed);
            let _ = p.tx.send(Ordre::Video { cle, pts: u64_a(&m, 16), data: m.slice(24..) });
        }
    }
    pub fn son(&self, id: u32, m: Bytes) {
        if id < PREMIER { return self.net.son(id, m) }
        if let Some(p) = self.web.poste(id) { let _ = p.tx.send(Ordre::Son { pts: u64_a(&m, 8), data: m.slice(16..) }); }
    }
    pub fn lien(&self, id: u32) -> Option<Lien> {
        if id < PREMIER { self.net.lien(id) } else { self.web.poste(id).map(|p| *verrou(&p.lien)) }
    }
    pub fn vire(&self, id: u32, raison: &str) {
        if id < PREMIER { self.net.vire(id, raison) } else if let Some(p) = self.web.poste(id) { let _ = p.tx.send(Ordre::Fin(raison.into())); }
    }
    pub fn envoi(&self, id: u32, bps: u32) {
        if let Some(p) = self.web.poste(id) { p.envoi.store(bps, Relaxed) }
    }
}

fn u64_a(b: &[u8], i: usize) -> u64 {
    b.get(i..i + 8).map_or(0, |x| u64::from_le_bytes(x.try_into().unwrap_or_default()))
}

// ---------------------------------------------------------------- la page

fn page() -> String {
    crate::serveur::HTML.replace("<script src=\"app.js\">", "<script src=\"web.js\"></script><script src=\"app.js\">")
}

fn adresse_tunnel(l: &str) -> Option<String> {
    let n = l.split_once("https://")?.1.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')).next()?;
    (n.ends_with(".trycloudflare.com") && !n.starts_with("api.")).then(|| n.to_string())
}

fn cloudflared() -> Option<std::path::PathBuf> {
    let env = |n: &str| std::env::var_os(n).map(std::path::PathBuf::from);
    let mut l: Vec<_> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).filter(|p| p.is_absolute()).map(|p| p.join("cloudflared.exe")).collect();
    l.extend(env("LOCALAPPDATA").map(|p| p.join(r"Microsoft\WinGet\Links\cloudflared.exe")));
    l.extend(["ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(|n| env(n)).map(|p| p.join(r"cloudflared\cloudflared.exe")));
    l.into_iter().find(|p| p.is_file())
}

fn chez_nous(c: &Coeur, h: &HeaderMap) -> bool {
    let a = verrou(&c.adresse);
    !a.is_empty() && h.get(header::HOST).is_some_and(|v| v.as_bytes() == a.as_bytes())
}

async fn fichier(State(w): State<Web>, h: HeaderMap, genre: &'static str, texte: String) -> Response {
    if !chez_nous(&w.0, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let csp = "default-src 'none'; script-src 'self' blob:; worker-src 'self' blob:; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
               media-src 'self' blob: mediastream:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    ([(header::CONTENT_TYPE, genre), (header::CACHE_CONTROL, "no-store"), (header::CONTENT_SECURITY_POLICY, csp),
      (header::REFERRER_POLICY, "no-referrer"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], texte).into_response()
}

/// Le navigateur se presente : code, pseudo, et de quoi se connecter en direct.
async fn offre(State(w): State<Web>, h: HeaderMap, corps: String) -> Response {
    let non = |t: String| (StatusCode::FORBIDDEN, axum::Json(json!({"texte": t}))).into_response();
    let origine = format!("http{}://{}", if w.0.local { "" } else { "s" }, verrou(&w.0.adresse));
    if !chez_nous(&w.0, &h) || h.get(header::ORIGIN).is_none_or(|v| v.as_bytes() != origine.as_bytes()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(v) = serde_json::from_str::<Value>(&corps) else { return StatusCode::BAD_REQUEST.into_response() };
    // (Cloudflare ecrit lui-meme cette ligne : le visiteur ne peut pas la changer)
    let ip = h.get("cf-connecting-ip").and_then(|v| v.to_str().ok()).unwrap_or("local").chars().take(64).collect::<String>();
    if let Err(t) = w.0.net.code_web(&ip, v["code"].as_str().unwrap_or("")).await {
        return non(t.into());
    }
    let Ok(_place) = w.0.porte.acquire().await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    if verrou(&w.0.postes).len() >= MAX {
        return non("C'est complet.".into());
    }
    match accueille(&w, v["nom"].as_str().unwrap_or(""), v["sdp"].as_str().unwrap_or("")).await {
        Ok(sdp) => axum::Json(json!({"sdp": sdp})).into_response(),
        Err(e) => {
            eprintln!("invite web : {e:#}");
            non("Connexion impossible avec ce navigateur. Essaie Chrome ou Edge à jour.".into())
        }
    }
}

// ---------------------------------------------------------------- la connexion

/// Une prise par famille d'adresses, sur la carte reseau qui va vers internet (se « connecter » en UDP n'envoie rien).
fn prises() -> Vec<UdpSocket> {
    [("0.0.0.0:0", "1.1.1.1:53"), ("[::]:0", "[2606:4700:4700::1111]:53")].into_iter().filter_map(|(ici, la)| {
        let s = Sonde::bind(ici).ok()?;
        s.connect(la).ok()?;
        let p = Sonde::bind(SocketAddr::new(s.local_addr().ok()?.ip(), 0)).ok()?;
        p.set_nonblocking(true).ok()?;
        UdpSocket::from_std(p).ok()
    }).collect()
}

/// Demande a un serveur STUN comment internet nous voit. Ce n'est qu'une question et une reponse (RFC 8489).
async fn vu_de_dehors(s: &UdpSocket) -> Option<SocketAddr> {
    let id: [u8; 12] = rand::random();
    let mut q = vec![0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42];
    q.extend(id);
    let v4 = s.local_addr().ok()?.is_ipv4();
    for serveur in STUN {
        if let Ok(l) = tokio::time::timeout(Duration::from_millis(500), tokio::net::lookup_host(serveur)).await
            && let Some(a) = l.ok().and_then(|mut l| l.find(|a| a.is_ipv4() == v4)) {
            let _ = s.send_to(&q, a).await;
        }
    }
    let mut b = [0; 600];
    tokio::time::timeout(Duration::from_millis(700), async {
        loop {
            if let Ok((n, _)) = s.recv_from(&mut b).await && let Some(a) = lit_stun(&b[..n], &id) {
                return a;
            }
        }
    }).await.ok()
}

fn lit_stun(b: &[u8], id: &[u8; 12]) -> Option<SocketAddr> {
    if b.get(..2)? != [1, 1] || b.get(8..20)? != id {
        return None;
    }
    let mut r = &b[20..];
    while r.len() >= 4 {
        let (quoi, n) = (u16::from_be_bytes([r[0], r[1]]), u16::from_be_bytes([r[2], r[3]]) as usize);
        let v = r.get(4..4 + n)?;
        if quoi == 0x20 && n >= 8 {
            let port = u16::from_be_bytes([v[2], v[3]]) ^ 0x2112;
            let cle: Vec<u8> = b[4..20].to_vec(); // le nombre magique, puis l'identifiant
            let clair: Vec<u8> = v[4..].iter().zip(&cle).map(|(a, b)| a ^ b).collect();
            let ip: IpAddr = if let Ok(a) = <[u8; 4]>::try_from(&clair[..]) { a.into() } else { <[u8; 16]>::try_from(&clair[..]).ok()?.into() };
            return Some(SocketAddr::new(ip, port));
        }
        r = r.get(4 + n.div_ceil(4) * 4..)?;
    }
    None
}

async fn accueille(w: &Web, nom: &str, sdp: &str) -> Result<String> {
    // les adresses « .local » de Chrome ne se lisent pas ici ; sur le meme reseau, c'est lui qui nous trouvera
    let sdp: String = sdp.lines().filter(|l| !(l.starts_with("a=candidate") && l.contains(".local"))).map(|l| format!("{l}\r\n")).collect();
    let offre = SdpOffer::from_sdp_string(&sdp).map_err(|e| anyhow!("offre illisible : {e}"))?;
    let prises = prises();
    if prises.is_empty() {
        bail!("pas de reseau");
    }
    let dehors = futures_util::future::join_all(prises.iter().map(vu_de_dehors)).await;
    let mut rtc = Rtc::builder()
        .clear_codecs().enable_h264(true).enable_opus(true, false)
        .set_stats_interval(Some(MESURE))
        .set_send_buffer_video(4000)
        .build(Instant::now());
    for (s, d) in prises.iter().zip(dehors) {
        let base = s.local_addr()?;
        rtc.add_local_candidate(Candidate::host(base, "udp")?);
        if let Some(d) = d.filter(|d| *d != base) {
            rtc.add_local_candidate(Candidate::server_reflexive(d, base, "udp")?);
        }
    }
    let reponse = rtc.sdp_api().accept_offer(offre)?.to_sdp_string();
    let (tx, rx) = mpsc::unbounded_channel();
    let lien = Lien { rtt_ms: 30.0, direct: true, mbps: 0.0, retard_ms: 0.0, sature: false };
    let poste = Arc::new(Poste { tx, lien: Mutex::new(lien), envoi: 2_000_000.into(), file: 0.into() });
    let id = w.0.prochain.fetch_add(1, Relaxed);
    verrou(&w.0.postes).insert(id, poste.clone());
    let (coeur, nom) = (w.0.clone(), crate::carnet::propre(nom));
    tokio::spawn(async move {
        let mut i = InviteWeb::new(id, nom, rtc, prises, poste, coeur.sortie.clone());
        if let Err(e) = i.vie(rx).await {
            eprintln!("invite web {id} : {e:#}");
        }
        verrou(&coeur.postes).remove(&id);
        if i.assis {
            let _ = coeur.sortie.send(DeInvite::Parti { id }).await;
        }
    });
    Ok(reponse)
}

struct InviteWeb {
    id: u32,
    nom: String,
    rtc: Rtc,
    prises: Vec<Arc<UdpSocket>>,
    poste: Arc<Poste>,
    sortie: mpsc::Sender<DeInvite>,
    assis: bool,
    image: Option<Mid>,
    audio: Option<Mid>,
    fil: Option<ChannelId>,
    vite: Option<ChannelId>,
    manette: u64, // numero du dernier etat de manette
    attend_cle: bool,
    cle_demandee: Option<Instant>,
    coupe: Option<Instant>,
    /// Les paquets a envoyer (d'ou, vers ou, quoi). Une image fait des dizaines de paquets : on les etale, sinon les box en perdent.
    /// (str0m sait etaler aussi, mais par paquets de 40 ms et avec sa propre idee du debit, qui se battrait avec ligne.rs)
    file: VecDeque<(SocketAddr, SocketAddr, Vec<u8>)>,
    octets: usize,
    credit: f64,
    vidage: Instant,
    rtt_min: f32,
    perte: f32,
    souci: Option<Instant>,
    recus: (Instant, u32),
    recu: Option<(f32, Instant)>, // Mb/s d'image, comptes par le navigateur
    avant: (u64, Instant), // dernier releve du compteur d'envoi
}

/// L'horloge de Windows bat a 15 ms : trop gros pour etaler les paquets. 1 ms tant qu'un navigateur est la.
struct Horloge;
impl Horloge {
    fn new() -> Self {
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        Horloge
    }
}
impl Drop for Horloge {
    fn drop(&mut self) {
        unsafe { windows::Win32::Media::timeEndPeriod(1) };
    }
}

impl InviteWeb {
    fn new(id: u32, nom: String, rtc: Rtc, prises: Vec<UdpSocket>, poste: Arc<Poste>, sortie: mpsc::Sender<DeInvite>) -> Self {
        InviteWeb { id, nom, rtc, prises: prises.into_iter().map(Arc::new).collect(), poste, sortie, assis: false, image: None, audio: None, fil: None,
            vite: None, manette: 0, attend_cle: true, cle_demandee: None, coupe: None, file: VecDeque::new(), octets: 0, credit: 0.0, vidage: Instant::now(), rtt_min: f32::MAX, perte: 0.0, souci: None, recus: (Instant::now(), 0), recu: None, avant: (0, Instant::now()) }
    }

    async fn vie(&mut self, mut rx: mpsc::UnboundedReceiver<Ordre>) -> Result<()> {
        let _horloge = Horloge::new();
        let (tx, mut paquets) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(512);
        let mut lecteurs = tokio::task::JoinSet::new(); // s'arretent avec nous
        for p in &self.prises {
            let (p, tx, ici) = (p.clone(), tx.clone(), p.local_addr()?);
            lecteurs.spawn(async move {
                let mut b = vec![0; 2048];
                loop {
                    match p.recv_from(&mut b).await {
                        Ok((n, de)) => if tx.send((ici, de, b[..n].to_vec())).await.is_err() { break },
                        Err(_) => tokio::time::sleep(Duration::from_millis(5)).await, // un envoi d'avant est tombe dans le vide
                    }
                }
            });
        }
        let debut = Instant::now();
        loop {
            let reveil = loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        self.octets += t.contents.len();
                        self.file.push_back((t.source, t.destination, t.contents.to_vec()));
                    }
                    Output::Event(e) => self.evenement(e).await?,
                }
            };
            self.etale().await;
            if !self.rtc.is_alive() || self.coupe.is_some_and(|c| c.elapsed() > COUPURE) {
                return Ok(());
            }
            if !self.assis && debut.elapsed() > ARRIVEE {
                bail!("pas de connexion directe");
            }
            let reveil = reveil.min(Instant::now() + Duration::from_millis(if self.file.is_empty() { 200 } else { 1 }));
            tokio::select! {
                biased;
                Some((ici, de, b)) = paquets.recv() => if let Ok(contents) = b.as_slice().try_into() {
                    let i = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source: de, destination: ici, contents });
                    if self.rtc.accepts(&i) { self.rtc.handle_input(i)? }
                },
                o = rx.recv() => match o {
                    Some(Ordre::Fin(t)) => {
                        self.ecrit(&json!({"type": "coupe", "texte": t}).to_string());
                        return self.vide(Duration::from_millis(400)).await;
                    }
                    Some(o) => self.ordre(o)?,
                    None => return Ok(()),
                },
                _ = tokio::time::sleep_until(reveil.into()) => self.rtc.handle_input(Input::Timeout(Instant::now()))?,
            }
        }
    }

    async fn etale(&mut self) {
        // trois fois plus vite que le debit moyen : une image part en un tiers de son temps
        let rythme = (self.poste.envoi.load(Relaxed) as f64 * 3.0).max(12e6) / 8.0;
        let t = Instant::now();
        self.credit = (self.credit + rythme * (t - self.vidage).as_secs_f64()).min((rythme * 0.004).max(6000.0));
        self.vidage = t;
        while self.credit > 0.0 && let Some((de, vers, b)) = self.file.pop_front() {
            self.credit -= b.len() as f64;
            self.octets -= b.len();
            if let Some(p) = self.prises.iter().find(|p| p.local_addr().is_ok_and(|a| a == de)) {
                let _ = p.send_to(&b, vers).await;
            }
        }
    }

    /// Laisse partir ce qui attend encore, puis c'est fini.
    async fn vide(&mut self, d: Duration) -> Result<()> {
        let fin = Instant::now() + d;
        while Instant::now() < fin {
            loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(_) => break,
                    Output::Transmit(t) => if let Some(p) = self.prises.iter().find(|p| p.local_addr().is_ok_and(|a| a == t.source)) {
                        let _ = p.send_to(&t.contents, t.destination).await;
                    },
                    Output::Event(_) => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
            self.rtc.handle_input(Input::Timeout(Instant::now()))?;
        }
        Ok(())
    }

    fn ecrit(&mut self, t: &str) {
        if let Some(mut c) = self.fil.and_then(|f| self.rtc.channel(f)) {
            let _ = c.write(false, t.as_bytes());
        }
    }

    fn ordre(&mut self, o: Ordre) -> Result<()> {
        let (mid, codec, pts, data) = match o {
            Ordre::Json(t) => { self.ecrit(&t); return Ok(()) }
            Ordre::Son { pts, data } => (self.audio, Codec::Opus, pts, data),
            Ordre::Video { cle, pts, data } => {
                self.poste.file.fetch_sub((data.len() + 24) as u64, Relaxed);
                // trop d'images en attente : on en saute jusqu'a la prochaine image cle
                if self.retard() > 0.4 {
                    self.attend_cle = true;
                    self.souci = Some(Instant::now());
                    return Ok(());
                }
                if self.attend_cle && !cle {
                    self.demande_cle();
                    return Ok(());
                }
                self.attend_cle = false;
                (self.image, Codec::H264, pts, data)
            }
            Ordre::Fin(_) => return Ok(()),
        };
        let Some(w) = mid.and_then(|m| self.rtc.writer(m)) else { return Ok(()) };
        // parmi ce que le navigateur sait lire : notre H264 est du « High »
        let pt = w.payload_params().filter(|p| p.spec().codec == codec)
            .max_by_key(|p| (p.spec().format.packetization_mode == Some(1), p.spec().format.profile_level_id.map_or(0, |x| x >> 16))).map(|p| p.pt());
        if let Some(pt) = pt {
            w.write(pt, Instant::now(), MediaTime::new(pts, Frequency::MICROS), data.to_vec())?;
        }
        Ok(())
    }

    /// Secondes d'image en attente d'envoi.
    fn retard(&self) -> f64 {
        self.octets as f64 * 8.0 / (self.poste.envoi.load(Relaxed) as f64 * 3.0).max(12e6)
    }

    fn demande_cle(&mut self) {
        if self.cle_demandee.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
            self.cle_demandee = Some(Instant::now());
            let _ = self.sortie.try_send(DeInvite::ImageCle { id: self.id });
        }
    }

    async fn evenement(&mut self, e: Event) -> Result<()> {
        match e {
            Event::MediaAdded(m) => if m.kind == MediaKind::Video { self.image = Some(m.mid) } else { self.audio = Some(m.mid) },
            Event::IceConnectionStateChange(s) => {
                self.coupe = if s.is_disconnected() { self.coupe.or(Some(Instant::now())) } else { None };
            }
            Event::ChannelOpen(c, nom) if nom == "vite" => self.vite = Some(c),
            Event::ChannelOpen(c, _) => if self.fil.is_none() {
                self.fil = Some(c);
                self.assis = true;
                let arrive = DeInvite::Arrive { id: self.id, nom: self.nom.clone(), qui: String::new(), ami: false, appli: String::new() };
                self.sortie.send(arrive).await?;
            },
            Event::ChannelClose(c) if Some(c) == self.fil => bail!("il est parti"),
            Event::ChannelData(d) => {
                // une souris a 1000 Hz passe large ; au-dela, ce n'est plus un joueur
                if self.recus.0.elapsed() > Duration::from_secs(1) { self.recus = (Instant::now(), 0) }
                self.recus.1 += 1;
                if self.recus.1 > 6000 { bail!("il inonde") }
                let Some(mut v) = Some(&d.data).filter(|d| d.len() < 8 << 10).and_then(|d| serde_json::from_slice::<Value>(d).ok()) else { return Ok(()) };
                if Some(d.id) == self.vite {
                    // les derniers changements, le plus recent a la fin : on ne rejoue que ceux qu'on n'a pas vus
                    let (n, Some(l)) = (v["n"].as_u64().unwrap_or(0), v["l"].as_array_mut()) else { return Ok(()) };
                    let neufs = n.saturating_sub(self.manette).min(l.len() as u64) as usize;
                    self.manette = self.manette.max(n);
                    for e in l.drain(..).rev().take(neufs).collect::<Vec<_>>().into_iter().rev().filter(|e| matches!(e["t"].as_str(), Some("g" | "gx"))) {
                        let _ = self.sortie.try_send(DeInvite::Manette { id: self.id, v: e });
                    }
                } else if v["type"] == "recu" {
                    self.recu = v["mbps"].as_f64().filter(|x| (0.0..1000.0).contains(x)).map(|x| (x as f32, Instant::now()));
                } else if v["type"] == "quitter" {
                    bail!("il est parti");
                } else {
                    let _ = self.sortie.try_send(DeInvite::Json { id: self.id, v });
                }
            }
            Event::KeyframeRequest(_) => { self.attend_cle = true; self.demande_cle() }
            Event::MediaEgressStats(s) if Some(s.mid) == self.image => {
                self.perte = s.loss.unwrap_or(0.0);
                if self.perte > 0.04 { self.souci = Some(Instant::now()) }
            }
            Event::PeerStats(s) => {
                if self.retard() > 0.2 { self.souci = Some(Instant::now()) }
                let retard_ms = (self.retard() * 1000.0) as f32;
                let mut l = verrou(&self.poste.lien);
                if let Some(r) = s.rtt.map(|r| r.as_secs_f32() * 1000.0) {
                    // l'aller-retour qui s'allonge : sa box ou la notre fait la queue
                    self.rtt_min = (self.rtt_min + 0.2).min(r);
                    if r > self.rtt_min + 80.0 { self.souci = Some(Instant::now()) }
                    l.rtt_ms = r;
                }
                // ce qui est parti pendant la derniere seconde, a peu pres
                let recent = (s.bytes_tx.saturating_sub(self.avant.0) * 8) as f32 / 1e6 / self.avant.1.elapsed().as_secs_f32().max(0.05);
                self.avant = (s.bytes_tx, Instant::now());
                // ce qui est vraiment arrive
                l.mbps = match self.recu {
                    Some((r, t)) if t.elapsed() < Duration::from_millis(1500) => r,
                    _ => (l.mbps + recent * (1.0 - self.perte)) / 2.0,
                };
                l.retard_ms = retard_ms;
                l.sature = self.souci.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "demande internet"]
    async fn stun_en_vrai() {
        let t = Instant::now();
        let p = prises();
        println!("{:?} prises {:?}", t.elapsed(), p.iter().map(|p| p.local_addr()).collect::<Vec<_>>().len());
        for p in &p {
            let d = vu_de_dehors(p).await;
            println!("{:?} v4 {} vu {}", t.elapsed(), p.local_addr().unwrap().is_ipv4(), d.is_some());
        }
        assert!(t.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn stun_et_tunnel() {
        let id = [7; 12];
        let mut b = vec![1, 1, 0, 12, 0x21, 0x12, 0xA4, 0x42];
        b.extend(id);
        b.extend([0, 0x20, 0, 8, 0, 1, 0x1F ^ 0x21, 0x90 ^ 0x12, 93 ^ 0x21, 184 ^ 0x12, 216 ^ 0xA4, 34 ^ 0x42]);
        assert_eq!(lit_stun(&b, &id), Some("93.184.216.34:8080".parse().unwrap()));
        assert_eq!(lit_stun(&b, &[8; 12]), None);
        (0..b.len()).for_each(|n| assert_eq!(lit_stun(&b[..n], &id), None));
        assert_eq!(adresse_tunnel("INF |  https://un-deux-trois.trycloudflare.com    |").as_deref(), Some("un-deux-trois.trycloudflare.com"));
        assert_eq!(adresse_tunnel("POST https://api.trycloudflare.com/tunnel"), None);
        assert_eq!(adresse_tunnel("https://trycloudflare.com.evil.com/"), None);
        assert!(page().contains("web.js\"></script><script src=\"app.js\">"));
    }
}
