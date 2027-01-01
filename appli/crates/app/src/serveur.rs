//! Le petit serveur local qui relie l'interface a l'appli. 127.0.0.1 seulement, jeton aleatoire dans l'adresse,
//! Host et Origin verifies : une page web ouverte ailleurs sur le PC ne peut pas s'y brancher.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{Options, hote, invite, maj, sys};

/// Ce que l'interface demande a la fenetre.
#[derive(Debug, Clone, Copy)]
pub enum Fenetre {
    PleinEcran(bool),
    /// la mise a jour est en place : on ferme et on rouvre
    Relance,
}

pub struct Ctx {
    pub port: u16,
    pub jeton: String,
    pub options: Options,
    pub carnet: crate::carnet::Classeur,
    pub fenetre: Box<dyn Fn(Fenetre) + Send + Sync>,
    /// passe a true quand on ferme l'appli : les sessions se terminent proprement
    pub fin: tokio::sync::watch::Sender<bool>,
    pub sessions: AtomicUsize,
    /// une version plus recente est sortie
    pub sortie: tokio::sync::watch::Sender<Option<String>>,
    /// sur un canape en ce moment : ce n'est pas l'heure de se relancer
    pub en_partie: AtomicBool,
    /// le bilan de la derniere partie, pret a coller
    pub bilan: std::sync::Mutex<String>,
}

impl Ctx {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/{}/", self.port, self.jeton)
    }
}

pub const HTML: &str = include_str!("../../../ui/index.html");
pub const CSS: &str = include_str!("../../../ui/style.css");
pub const JS: &str = include_str!("../../../ui/app.js");

pub async fn sers(prise: tokio::net::TcpListener, ctx: Arc<Ctx>) -> std::io::Result<()> {
    let j = &ctx.jeton;
    let app = Router::new()
        .route(&format!("/{j}/"), get(async |c, h| fichier(c, h, "text/html; charset=utf-8", HTML).await))
        .route(&format!("/{j}/style.css"), get(async |c, h| fichier(c, h, "text/css; charset=utf-8", CSS).await))
        .route(&format!("/{j}/app.js"), get(async |c, h| fichier(c, h, "text/javascript; charset=utf-8", JS).await))
        .route(&format!("/{j}/ws"), get(branche))
        .with_state(ctx);
    axum::serve(prise, app).await
}

fn hote_ok(ctx: &Ctx, h: &HeaderMap) -> bool {
    h.get(header::HOST).is_some_and(|v| v.as_bytes() == format!("127.0.0.1:{}", ctx.port).as_bytes())
}

async fn fichier(State(ctx): State<Arc<Ctx>>, h: HeaderMap, genre: &'static str, texte: &'static str) -> Response {
    if !hote_ok(&ctx, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let csp = "default-src 'none'; script-src 'self' blob: data:; worker-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; \
               img-src 'self' data: blob:; media-src blob:; connect-src 'self' ws://127.0.0.1:*; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    ([(header::CONTENT_TYPE, genre), (header::CACHE_CONTROL, "no-store"), (header::CONTENT_SECURITY_POLICY, csp),
      (header::REFERRER_POLICY, "no-referrer")], texte).into_response()
}

async fn branche(State(ctx): State<Arc<Ctx>>, h: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let origine = format!("http://127.0.0.1:{}", ctx.port);
    if !hote_ok(&ctx, &h) || h.get(header::ORIGIN).is_none_or(|v| v.as_bytes() != origine.as_bytes()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(1 << 18).on_upgrade(move |ws| session(ws, ctx))
}

/// Vers l'interface. Jamais bloquant : si la page ne suit plus, les images sautent (jusqu'a la prochaine image cle).
#[derive(Clone)]
pub struct Sortie {
    tx: mpsc::UnboundedSender<Message>,
    file: Arc<AtomicUsize>,
    attend_cle: Arc<AtomicBool>,
}

const FILE_MAX: usize = 24 << 20; // 24 Mo en attente = la page est vraiment bloquee

impl Sortie {
    pub fn json(&self, v: Value) {
        let _ = self.tx.send(Message::Text(v.to_string().into()));
    }
    fn binaire(&self, b: Bytes) {
        self.file.fetch_add(b.len(), Ordering::Relaxed);
        let _ = self.tx.send(Message::Binary(b));
    }
    /// Apercu et son : on peut en sauter sans rien casser.
    pub fn leger(&self, b: Bytes) {
        if self.file.load(Ordering::Relaxed) < FILE_MAX / 8 {
            self.binaire(b);
        }
    }
    /// Renvoie false quand il faut redemander une image cle.
    pub fn video(&self, b: Bytes) -> bool {
        let cle = b.get(1).is_some_and(|d| d & 1 != 0);
        if self.file.load(Ordering::Relaxed) > FILE_MAX {
            self.attend_cle.store(true, Ordering::Relaxed);
            return true; // ca deborde : on redemandera une fois la file videe
        }
        if cle {
            self.attend_cle.store(false, Ordering::Relaxed);
        } else if self.attend_cle.load(Ordering::Relaxed) {
            return false;
        }
        self.binaire(b);
        true
    }
}

pub struct Ui {
    rx: futures_util::stream::SplitStream<WebSocket>,
    pub out: Sortie,
    pub ctx: Arc<Ctx>,
}

impl Ui {
    /// Prochain message de l'interface ; None quand elle est fermee.
    pub async fn recoit(&mut self) -> Option<Value> {
        use futures_util::StreamExt;
        loop {
            let mut fin = self.ctx.fin.subscribe();
            let m = tokio::select! {
                m = self.rx.next() => m?,
                _ = fin.wait_for(|f| *f) => return None,
            };
            match m {
                Ok(Message::Text(t)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        return Some(v);
                    }
                }
                Ok(Message::Close(_)) | Err(_) => return None,
                _ => {}
            }
        }
    }

    /// Les demandes valables partout. Renvoie true si c'est traite.
    pub fn commun(&self, v: &Value) -> bool {
        match genre(v) {
            "plein_ecran" => {
                let on = v["on"] == true;
                (self.ctx.fenetre)(Fenetre::PleinEcran(on));
                self.out.json(json!({"type": "plein_ecran", "on": on}));
            }
            "presse" => self.accueil(),
            "copie_bilan" => {
                let t = self.ctx.bilan.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if !t.is_empty() && sys::copie(&t) { self.out.json(json!({"type": "bilan_copie"})) }
            }
            // faire de la place avant de rejoindre : ca prend du temps, donc a cote
            "ouvertes" => {
                let (out, essai) = (self.out.clone(), self.ctx.options.local);
                tokio::task::spawn_blocking(move || {
                    let l: Value = crate::menage::liste(essai).iter().map(|a| json!({"cle": a.cle, "nom": a.nom, "mo": a.mo})).collect();
                    out.json(json!({"type": "ouvertes", "apps": l}));
                });
            }
            "ferme" => {
                let (out, essai) = (self.out.clone(), self.ctx.options.local);
                let cles = v["cles"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect();
                tokio::task::spawn_blocking(move || out.json(json!({"type": "fermees", "reste": crate::menage::ferme(&cles, essai)})));
            }
            "oublie_canape" => {
                self.ctx.carnet.change(|c| c.canapes.retain(|f| v["qui"] != f.qui.as_str()));
                self.accueil();
            }
            _ => return false,
        }
        true
    }

    fn accueil(&self) {
        let presse = sys::presse_papiers().and_then(|t| canape_net::trouve_invitation(&t));
        let c = self.ctx.carnet.lit();
        let canapes: Value = c.canapes.iter().rev().map(|f| json!({"qui": f.qui, "nom": f.nom})).collect();
        let derniere = Some(c.derniere).filter(|d| self.ctx.options.neuf && !d.is_empty());
        self.out.json(json!({"type": "accueil", "version": maj::moi().version, "presse": presse, "derniere": derniere, "pseudo": c.pseudo, "canapes": canapes}));
    }
}

pub fn genre(v: &Value) -> &str {
    v["type"].as_str().unwrap_or("")
}

async fn session(ws: WebSocket, ctx: Arc<Ctx>) {
    use futures_util::{SinkExt, StreamExt};
    let (mut tx, rx) = ws.split();
    let (file_tx, mut file_rx) = mpsc::unbounded_channel::<Message>();
    let file = Arc::new(AtomicUsize::new(0));
    let restant = file.clone();
    let envoi = tokio::spawn(async move {
        while let Some(m) = file_rx.recv().await {
            let n = if let Message::Binary(b) = &m { b.len() } else { 0 };
            if tx.send(m).await.is_err() {
                break;
            }
            restant.fetch_sub(n, Ordering::Relaxed);
        }
    });
    let out = Sortie { tx: file_tx, file, attend_cle: Default::default() };
    let mut ui = Ui { rx, out, ctx };
    ui.ctx.sessions.fetch_add(1, Ordering::SeqCst);
    ui.accueil();
    let mut sortie = ui.ctx.sortie.subscribe();
    sortie.mark_changed(); // elle est peut-etre deja trouvee
    let mut telecharge = None::<tokio::task::JoinHandle<()>>;
    loop {
        let v = tokio::select! {
            v = ui.recoit() => match v { Some(v) => v, None => break },
            Ok(()) = sortie.changed() => {
                if let Some(v) = sortie.borrow_and_update().clone() { ui.out.json(json!({"type": "maj", "etat": "dispo", "version": v})) }
                continue;
            }
        };
        if ui.commun(&v) {
            continue;
        }
        if genre(&v) == "maj" {
            let n = ui.ctx.sortie.borrow().clone();
            if let Some(n) = n && telecharge.as_ref().is_none_or(|t| t.is_finished()) {
                telecharge = Some(tokio::spawn(maj::depuis_l_accueil(ui.ctx.clone(), n, ui.out.clone())));
            }
            continue;
        }
        if let Some(nom) = v["nom"].as_str().map(crate::carnet::propre).filter(|n| !n.is_empty()) {
            ui.ctx.carnet.change(|c| c.pseudo = nom);
        }
        if !matches!(genre(&v), "creer" | "rejoindre") { continue }
        ui.ctx.en_partie.store(true, Ordering::SeqCst);
        let fini = match genre(&v) {
            "creer" => hote::session(&mut ui, &v).await,
            _ => invite::session(&mut ui, &v).await,
        };
        (ui.ctx.fenetre)(Fenetre::PleinEcran(false));
        if fini.is_none() {
            break; // la fenetre est fermee
        }
        ui.ctx.en_partie.store(false, Ordering::SeqCst);
        ui.accueil();
        sortie.mark_changed();
    }
    let ctx = ui.ctx.clone();
    drop(ui);
    let _ = tokio::time::timeout(std::time::Duration::from_millis(300), envoi).await;
    ctx.sessions.fetch_sub(1, Ordering::SeqCst);
}
