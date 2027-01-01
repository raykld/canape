//! Réglages QUIC : tout est pensé pour du temps réel, pas pour télécharger vite.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use iroh::endpoint::{
    AckFrequencyConfig, Connection, Controller, ControllerFactory, PortmapperConfig, QuicTransportConfig, presets,
};
use iroh::{Endpoint, RelayMode, SecretKey};
use noq_proto::congestion::{Bbr3Config, CubicConfig};

use crate::controleur::TempsReel;
use crate::{ALPN, ALPN_MAJ, IMAGE_MAX, ms};

/// Plus de nouvelles pendant ce temps : la connexion est morte.
const SILENCE_MAX: Duration = Duration::from_secs(5);
/// Une route (wifi, câble, relais) muette aussi longtemps est abandonnée, on passe par une autre.
const ROUTE_MUETTE: Duration = Duration::from_secs(4);
const PING: Duration = Duration::from_secs(1);

#[doc(hidden)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub enum Controleur {
    #[default]
    TempsReel,
    Bbr3,
    Cubic,
}

/// Pour les essais seulement.
#[doc(hidden)]
#[derive(Clone)]
pub struct Banc {
    /// N'écouter que sur cette adresse. Avec 127.0.0.1, Windows ne demande rien pour le pare-feu.
    pub ecoute: Option<IpAddr>,
    /// Passer par cette adresse au lieu de celles de l'invitation (relais UDP de test).
    pub passe_par: Option<SocketAddr>,
    /// Ne garder que l'identité de l'invitation, pour essayer la découverte publique.
    pub par_identite: bool,
    /// L'identité à prendre. `None` : une toute neuve.
    pub cle: Option<[u8; 32]>,
    pub controle: Controleur,
}

impl Default for Banc {
    fn default() -> Self {
        Banc {
            ecoute: std::env::var("CANAPE_ECOUTE").ok().and_then(|a| a.parse().ok()),
            passe_par: None,
            par_identite: false,
            cle: None,
            controle: Controleur::default(),
        }
    }
}

/// Prépare une prise réseau avec l'identité demandée, ou une toute neuve.
pub async fn prise(hote: bool, local_seulement: bool, banc: &Banc) -> Result<Endpoint> {
    horloge_precise();
    let mut b = if local_seulement {
        Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).portmapper_config(PortmapperConfig::Disabled)
    } else {
        Endpoint::builder(presets::N0)
    };
    if let Some(ip) = banc.ecoute {
        b = b.clear_ip_transports().bind_addr(SocketAddr::new(ip, 0))?;
        b = b.portmapper_config(PortmapperConfig::Disabled);
    }
    if hote {
        b = b.alpns(vec![ALPN.to_vec(), ALPN_MAJ.to_vec()]);
    }
    let p = b.secret_key(banc.cle.map_or_else(SecretKey::generate, |c| SecretKey::from_bytes(&c))).transport_config(reglages(hote, banc.controle)?).bind().await;
    p.map_err(|e| anyhow!("Le réseau ne démarre pas : {e:#}"))
}

fn reglages(hote: bool, controle: Controleur) -> Result<QuicTransportConfig> {
    let r = QuicTransportConfig::builder()
        .max_idle_timeout(Some(SILENCE_MAX.try_into()?))
        .keep_alive_interval(PING)
        .default_path_max_idle_timeout(ROUTE_MUETTE)
        .default_path_keep_alive_interval(PING)
        .datagram_receive_buffer_size(Some(64 << 10));
    Ok(if hote {
        // l'invité n'ouvre qu'un flux (le contrôle), et on ne garde que très peu de ce qu'il envoie
        let mut acks = AckFrequencyConfig::default();
        acks.max_ack_delay(Some(Duration::from_millis(5)));
        r.max_concurrent_bidi_streams(1u32.into())
            .max_concurrent_uni_streams(0u32.into())
            .stream_receive_window((256u32 << 10).into())
            .receive_window((512u32 << 10).into())
            .send_window(32 << 20)
            .datagram_send_buffer_size(4 << 10) // ~100 ms de son : au-delà il est trop vieux pour servir
            .ack_frequency_config(Some(acks))
            .congestion_controller_factory(match controle {
                Controleur::TempsReel => Arc::new(TempsReel),
                Controleur::Bbr3 => Arc::new(Bbr3Config::default()),
                Controleur::Cubic => Arc::new(CubicConfig::default()),
            })
    } else {
        r.max_concurrent_bidi_streams(0u32.into())
            .max_concurrent_uni_streams(256u32.into())
            .stream_receive_window((IMAGE_MAX as u32 + 1024).into())
            .receive_window((32u32 << 20).into())
            .datagram_send_buffer_size(8 << 10)
            .congestion_controller_factory(Arc::new(Constant))
    }
    .build())
}

/// Côté invité, on n'envoie que des manettes et des touches, quelques kilo-octets par seconde : freiner
/// parce qu'un paquet s'est perdu ne ferait qu'ajouter du retard.
#[derive(Clone, Copy, Debug)]
struct Constant;

impl ControllerFactory for Constant {
    fn build(self: Arc<Self>, _: Instant, _: u16) -> Box<dyn Controller> {
        Box::new(Constant)
    }
}

impl Controller for Constant {
    fn on_congestion_event(&mut self, _: Instant, _: Instant, _: bool, _: bool, _: u64, _: u64) {}
    fn on_mtu_update(&mut self, _: u16) {}
    fn window(&self) -> u64 {
        256 << 10
    }
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Constant)
    }
    fn initial_window(&self) -> u64 {
        self.window()
    }
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}

/// (aller-retour en ms, en direct ?) de la route utilisée en ce moment.
pub fn route(conn: &Connection) -> (f32, bool) {
    let routes = conn.paths();
    let r = routes.iter().find(|p| p.is_selected()).or_else(|| routes.iter().next());
    r.map_or((0., false), |p| (ms(p.rtt()), p.is_ip()))
}

/// Par défaut l'horloge de Windows bat toutes les 15,6 ms : trop grossier pour étaler les paquets d'une
/// image ou renvoyer une manette au bout de 20 ms.
fn horloge_precise() {
    static FAIT: Once = Once::new();
    #[cfg(windows)]
    FAIT.call_once(|| {
        #[repr(C)]
        struct Economie {
            version: u32,
            controle: u32,
            etat: u32,
        }
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(ms: u32) -> u32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetProcessInformation(p: isize, classe: i32, info: *const Economie, taille: u32) -> i32;
        }
        // Windows 11 oublie la demande quand notre fenêtre est cachée (par le jeu, justement), sauf si on
        // lui dit que non : ProcessPowerThrottling (4), IGNORE_TIMER_RESOLUTION (4) contrôlé et éteint.
        let e = Economie { version: 1, controle: 4, etat: 0 };
        unsafe {
            timeBeginPeriod(1);
            SetProcessInformation(GetCurrentProcess(), 4, &e, size_of::<Economie>() as u32);
        }
    });
    #[cfg(not(windows))]
    FAIT.call_once(|| {});
}
