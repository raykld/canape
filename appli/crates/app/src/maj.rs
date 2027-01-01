//! La mise a jour : elle vient de la page GitHub de Canape, ou de l'hote qui donne son propre programme. Dans les deux cas on verifie la
//! signature avant de se remplacer : une page piratee ne peut rien installer.
//! Tout se passe dans le dossier de l'appli, donc sans droits admin.
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, atomic::{AtomicBool, AtomicUsize, Ordering}};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use canape_net::{numero, version_signee};

use crate::serveur::Ctx;

/// La page des versions. Les essais en mettent une fausse (`CANAPE_MAJ`) : sans la signature, elle ne sert a rien.
const PAGE: &str = "https://github.com/raykld/canape/releases";
const EXE_MAX: usize = 200 << 20;

pub struct Moi {
    pub version: String,
    /// Notre programme, s'il est signe : on peut le donner aux autres.
    pub exe: Option<Bytes>,
}

pub fn moi() -> &'static Moi {
    static M: OnceLock<Moi> = OnceLock::new();
    M.get_or_init(|| {
        let exe = std::env::current_exe().and_then(std::fs::read).unwrap_or_default();
        match version_signee(&exe) {
            Some(version) => Moi { version, exe: Some(exe.into()) },
            None => Moi { version: env!("CARGO_PKG_VERSION").into(), exe: None },
        }
    })
}

pub fn plus_recente(v: &str) -> bool {
    numero(v).is_some_and(|v| Some(v) > numero(&moi().version))
}

fn a_cote(fin: &str) -> Result<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    let autre = exe.with_extension(fin);
    Ok((exe, autre))
}

/// Remplace notre programme. Windows interdit d'ecraser un programme ouvert, mais pas de le renommer.
pub fn installe(neuf: &[u8]) -> Result<()> {
    let Some(v) = version_signee(neuf) else { bail!("La mise à jour n'est pas signée par le créateur de Canapé : je la refuse.") };
    if !plus_recente(&v) {
        bail!("Tu as déjà la dernière version.");
    }
    let (exe, ancien) = a_cote("ancien")?;
    let (_, tmp) = a_cote("neuf")?;
    let ecrit = "Impossible d'écrire dans le dossier de Canapé. Mets Canape.exe sur ton Bureau, puis réessaie.";
    std::fs::write(&tmp, neuf).context(ecrit)?;
    let _ = std::fs::remove_file(&ancien);
    if let Err(e) = std::fs::rename(&exe, &ancien) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context(ecrit);
    }
    if let Err(e) = std::fs::rename(&tmp, &exe) {
        let _ = std::fs::rename(&ancien, &exe); // on remet tout comme avant
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context(ecrit);
    }
    POSEE.store(true, Ordering::SeqCst);
    Ok(())
}

/// La nouvelle version est en place, il ne reste qu'a relancer.
static POSEE: AtomicBool = AtomicBool::new(false);

fn page() -> String {
    std::env::var("CANAPE_MAJ").unwrap_or_else(|_| PAGE.into())
}

fn client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().tls_backend_native().user_agent("Canape").connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(20)).build()
}

/// Le numero de la derniere version sortie, si elle est plus recente que la notre.
async fn cherche() -> Result<Option<String>> {
    // GitHub renvoie « latest » vers la derniere version : son adresse suffit
    let r = client()?.get(format!("{}/latest", page())).send().await?.error_for_status()?;
    let v = r.url().path().rsplit('/').next().unwrap_or("").trim_start_matches('v').to_string();
    Ok(Some(v).filter(|v| plus_recente(v)))
}

/// Regarde au demarrage, puis de temps en temps, si une version est sortie.
pub async fn guette(ctx: Arc<Ctx>) {
    if ctx.options.local && std::env::var_os("CANAPE_MAJ").is_none() {
        return;
    }
    loop {
        if let Ok(Some(v)) = cherche().await {
            ctx.sortie.send_replace(Some(v));
            return;
        }
        tokio::time::sleep(Duration::from_secs(3 * 3600)).await;
    }
}

/// Telecharge cette version et l'installe. `avance` : le pourcentage.
pub async fn depuis_la_page(v: &str, avance: impl Fn(usize)) -> Result<()> {
    let arrive = async {
        let mut r = client()?.get(format!("{}/download/v{v}/Canape.exe", page())).send().await?.error_for_status()?;
        let total = r.content_length().unwrap_or(0) as usize;
        let mut exe = Vec::new();
        while let Some(m) = r.chunk().await? {
            if exe.len() + m.len() > EXE_MAX { bail!("trop gros") }
            exe.extend_from_slice(&m);
            avance(exe.len() * 100 / total.max(exe.len()));
        }
        anyhow::Ok(exe)
    };
    let exe = arrive.await.map_err(|_| anyhow::anyhow!("La mise à jour n'est pas arrivée. Réessaie."))?;
    tokio::task::spawn_blocking(move || installe(&exe)).await?
}

/// La mise a jour demandee depuis l'accueil. Si une partie a commence entre-temps, elle attendra le prochain lancement.
pub async fn depuis_l_accueil(ctx: Arc<Ctx>, v: String, out: crate::serveur::Sortie) {
    let dit = |m| if !ctx.en_partie.load(Ordering::SeqCst) { out.json(m) };
    let pc = AtomicUsize::new(101);
    let r = if POSEE.load(Ordering::SeqCst) { Ok(()) } else { depuis_la_page(&v, |n| if pc.swap(n, Ordering::Relaxed) != n { dit(serde_json::json!({"type": "maj", "etat": "cours", "pc": n})) }).await };
    match r {
        Ok(()) if ctx.en_partie.load(Ordering::SeqCst) => {}
        Ok(()) => {
            dit(serde_json::json!({"type": "maj", "etat": "pret"}));
            (ctx.fenetre)(crate::serveur::Fenetre::Relance);
        }
        Err(e) => dit(serde_json::json!({"type": "maj", "etat": "erreur", "texte": format!("{e}")})),
    }
}

/// Ouvre la nouvelle version, qui attend que celle-ci soit fermee.
pub fn relance() -> Result<()> {
    let options = std::env::args().skip(1).filter(|a| matches!(a.as_str(), "--local" | "--mire"));
    std::process::Command::new(std::env::current_exe()?).args(options).arg("--apres").arg(std::process::id().to_string()).spawn()?;
    Ok(())
}

/// Au demarrage : attend la fin de l'ancienne version si on la remplace, et efface ce qu'il en reste.
pub fn menage(apres: Option<u32>) {
    if let Some(pid) = apres {
        crate::sys::attends_fin(pid, 10_000);
    }
    if let Ok((_, ancien)) = a_cote("ancien") {
        let _ = std::fs::remove_file(ancien);
    }
}
