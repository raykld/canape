#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Canape : joue a 5 a distance (toi + 4) comme si vous etiez sur le meme canape.
//! Une seule appli pour l'hote et pour les invites. Rien a installer, pas de droits admin.
mod bilan;
mod carnet;
mod hote;
mod ligne;
mod invite;
mod maj;
mod menage;
mod regles;
mod serveur;
mod sys;
mod web;

use std::sync::Arc;

use serveur::{Ctx, Fenetre};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Fullscreen, Icon, Theme, WindowBuilder};
use wry::{NewWindowResponse, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

pub struct Options {
    /// image de test a la place de l'ecran
    pub mire: bool,
    /// tests hors ligne : aucun service public
    pub local: bool,
    /// on vient de se mettre a jour
    pub neuf: bool,
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a_t_on = |x: &str| a.iter().any(|y| y == x);
    let apres = a.iter().position(|x| x == "--apres").and_then(|i| a.get(i + 1)?.parse().ok());
    maj::menage(apres);
    std::thread::spawn(maj::moi); // lire et verifier notre programme prend un instant
    let options = Options { mire: a_t_on("--mire"), local: a_t_on("--local"), neuf: apres.is_some() };
    if let Err(e) = if a_t_on("--sans-fenetre") { sans_fenetre(options) } else { fenetre(options) } {
        sys::message(&format!("Canapé n'a pas pu démarrer.\n\n{e}"));
        std::process::exit(1);
    }
}

fn lance(rt: &tokio::runtime::Runtime, options: Options, f: impl Fn(Fenetre) + Send + Sync + 'static) -> anyhow::Result<Arc<Ctx>> {
    // toujours le meme port si possible : le pseudo et les reglages sont retenus par adresse
    let prise = rt.block_on(async {
        match tokio::net::TcpListener::bind("127.0.0.1:47815").await {
            Ok(p) => Ok(p),
            Err(_) => tokio::net::TcpListener::bind("127.0.0.1:0").await,
        }
    })?;
    let ctx = Arc::new(Ctx {
        port: prise.local_addr()?.port(),
        jeton: format!("{:032x}", rand::random::<u128>()),
        carnet: carnet::Classeur::ouvre(options.local),
        options,
        fenetre: Box::new(f),
        fin: tokio::sync::watch::Sender::new(false),
        sessions: Default::default(),
        sortie: Default::default(),
        en_partie: false.into(),
        bilan: Default::default(),
    });
    rt.spawn(serveur::sers(prise, ctx.clone()));
    rt.spawn(maj::guette(ctx.clone()));
    Ok(ctx)
}

/// Pour les tests : l'adresse est affichee, on ouvre l'interface dans un navigateur.
fn sans_fenetre(options: Options) -> anyhow::Result<()> {
    let _ = unsafe {
        windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    };
    let rt = tokio::runtime::Runtime::new()?;
    let ctx = lance(&rt, options, |f| println!("{f:?}"))?;
    println!("{}", ctx.url());
    // stdin ferme = le test est fini
    let mut s = String::new();
    while std::io::stdin().read_line(&mut s)? > 0 {}
    ferme(&ctx);
    Ok(())
}

/// Relache les touches, debranche les manettes et previent les potes, en 2 s max.
fn ferme(ctx: &Ctx) {
    ctx.fin.send_replace(true);
    for _ in 0..100 {
        if ctx.sessions.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn fenetre(options: Options) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let boucle = EventLoopBuilder::<Fenetre>::with_user_event().build();
    let proxy = boucle.create_proxy();
    let ctx = lance(&rt, options, move |f| {
        let _ = proxy.send_event(f);
    })?;
    let icone = Icon::from_rgba(include_bytes!(concat!(env!("OUT_DIR"), "/icone.rgba")).to_vec(), 64, 64).ok();
    let fond = (20, 70, 76, 255);
    let fen = WindowBuilder::new()
        .with_title("Canapé")
        .with_inner_size(LogicalSize::new(1120.0, 860.0))
        .with_min_inner_size(LogicalSize::new(760.0, 560.0))
        .with_window_icon(icone)
        .with_theme(Some(Theme::Dark))
        .with_background_color(fond)
        .build(&boucle)?;
    let dossier = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("Canape").join("WebView2"));
    let mut contexte = WebContext::new(dossier);
    let url = ctx.url();
    let chez_nous = url.clone();
    let _vue = WebViewBuilder::new_with_web_context(&mut contexte)
        .with_background_color(fond)
        .with_autoplay(true)
        .with_devtools(cfg!(debug_assertions))
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false) // pas de F5, Ctrl+P... : ces touches vont au jeu
        .with_hotkeys_zoom(false)
        .with_general_autofill_enabled(false)
        .with_navigation_handler(move |u| u.starts_with(&chez_nous))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_url(&url)
        .build(&fen)
        .map_err(|e| anyhow::anyhow!("Il manque WebView2, un composant de Windows. Installe-le depuis\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703\npuis relance Canapé.\n\n({e})"))?;
    let mut rt = Some(rt);
    boucle.run(move |e, _, flux| {
        *flux = ControlFlow::Wait;
        match e {
            Event::UserEvent(Fenetre::Relance) => {
                fen.set_visible(false);
                if let Err(e) = maj::relance() {
                    sys::message(&format!("Canapé est à jour, mais ne s'est pas rouvert tout seul. Rouvre-le.\n\n{e}"));
                }
                *flux = ControlFlow::Exit;
            }
            Event::UserEvent(Fenetre::PleinEcran(on)) => fen.set_fullscreen(on.then_some(Fullscreen::Borderless(None))),
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                fen.set_visible(false);
                *flux = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                ferme(&ctx);
                if let Some(rt) = rt.take() {
                    rt.shutdown_timeout(std::time::Duration::from_millis(300));
                }
            }
            _ => {}
        }
    })
}
