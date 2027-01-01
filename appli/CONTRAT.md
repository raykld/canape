# Canapé, vraie appli : contrat entre les morceaux

Un seul `Canape.exe` Windows (Rust), pour l'hôte et pour les invités. Pas de Chrome, pas de Python, rien à
installer, pas de droits admin (sauf le driver manettes ViGEmBus, chez l'hôte seulement, déjà présent).
Hôte : i7-12700KF, RTX 5070, écran 2560x1440 240 Hz, Windows 11. Jusqu'à 4 invités.
L'apparence (verre liquide, canapé, télé) ne change pas.

    hôte :   écran -> [video] -> app -> [net] ==== QUIC chiffré, direct ==== [net] -> app -> WebSocket local -> interface
             son   -> [audio] ->                                                     (décodage WebCodecs matériel)
             jeu  <- [input] <- app <- [net] <================================= app <- interface (manette, clavier, souris)

L'interface est une page HTML embarquée dans l'exe, affichée par WebView2 (composant de Windows), qui parle à
l'appli par un WebSocket sur 127.0.0.1. Capture, encodage, son, réseau et manettes sont natifs.

Une image est encodée UNE fois par qualité (hauteur + codec), puis envoyée à tous ceux qui la demandent.

## Règles pour tout le monde
- Chaque agent ne modifie QUE son dossier. Pas de git. Ne pas toucher à `../partage.py`, `../Lancer.bat`, `../CLAUDE.md`.
- `cargo build -p <ma crate>` (debug ou `--release`), dossier `target` commun : attendre le verrou est normal.
  Les ajouts de dépendances passent par `cargo add -p <ma crate>`. RAM : 16 Go, ne pas lancer plusieurs builds à la fois.
- L'exe est lié avec `crt-static`. Aucune DLL à livrer à côté.
- Commentaires et messages en français, simple et décontracté, dans le style de `partage.py`. Code compact, sans
  couche inutile. Pas de `unwrap()` sur ce qui peut vraiment échouer : une erreur ne doit jamais faire tomber la session.
- L'utilisateur est peut-être devant son PC : aucune fenêtre visible, aucun son joué fort, aucun mouvement de souris
  ou frappe au-delà du strict nécessaire, ne jamais arrêter un programme qu'on n'a pas lancé soi-même.
  Son écran est privé : tester avec la mire ; une vraie capture d'écran ne doit jamais être regardée ni laissée sur le disque.
- Tout ce qui arrive du réseau est hostile : tailles bornées, JSON validé, pas de panique possible.
- Fichiers de test temporaires dans `appli/tmp/<ma crate>/`, à nettoyer à la fin. Tests utiles dans `examples/` ou `#[cfg(test)]`.
- Mesurer pour de vrai avant d'affirmer. Dire ce qui n'a pas été testé.

## Format binaire (identique sur le réseau et vers l'interface), petit-boutiste
Vidéo, 24 octets puis les données (Annex B pour H264/HEVC, avec VPS/SPS/PPS devant chaque image clé ; OBU pour AV1) :
`u8 genre=1, u8 drapeaux (bit0 = image clé), u8 codec (1 H264, 2 HEVC, 3 AV1), u8 0, u16 largeur, u16 hauteur, u32 seq, u32 flux, u64 pts_us`
- `seq` monte de 1 en 1 dans un flux. `flux` change à chaque fois que l'encodeur est recréé ou que l'invité change de qualité :
  le premier morceau d'un nouveau flux est toujours une image clé. `pts_us` : horloge de l'hôte, monotone.
Son, 16 octets puis un paquet Opus : `u8 genre=2, u8 0, u16 0, u32 seq, u64 pts_us`. 48 kHz stéréo, paquets de 10 ms.
Aperçu hôte (local seulement), 8 octets puis RGBA : `u8 genre=3, u8 0, u16 0, u16 largeur, u16 hauteur`.

## crates/video (canape-video)
```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Codec { H264 = 1, Hevc = 2, Av1 = 3 }
pub struct Ecran { pub id: String, pub nom: String, pub x: i32, pub y: i32, pub w: i32, pub h: i32, pub principal: bool }
pub fn ecrans() -> anyhow::Result<Vec<Ecran>>;          // pixels physiques, coordonnées du bureau virtuel
pub fn codecs() -> Vec<Codec>;                          // ceux que la carte graphique encode vraiment
pub enum Source { Ecran(String), Mire { w: u32, h: u32 } }   // Mire : image de test animée, générée sur la carte
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub struct Cle { pub hauteur: u32, pub codec: Codec }
#[derive(Clone, Copy, PartialEq, Debug)] pub struct Reglage { pub cle: Cle, pub debit: u32 /* bit/s */ }
pub struct Image { pub cle: Cle, pub flux: u32, pub seq: u32, pub image_cle: bool, pub w: u16, pub h: u16, pub pts_us: u64,
                   pub encode_us: u32 /* capture -> bits prêts */, pub data: bytes::Bytes }
pub enum Evenement { Image(Image), Apercu { w: u16, h: u16, rgba: bytes::Bytes }, Arret(String) }
pub struct Capture;                                     // Drop = tout s'arrête proprement
impl Capture {
  pub fn demarre(source: Source, fps: u32, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> anyhow::Result<Capture>;
  pub fn flux(&self, reglages: &[Reglage]);             // la liste voulue : crée, retire, change le débit SANS recréer l'encodeur
  pub fn image_cle(&self, cle: Cle);                    // demande une image clé (regroupées, 4 par seconde max)
  pub fn fps(&self, fps: u32);                          // 30 ou 60, à chaud
}
```
Hauteurs demandées : 540, 720, 1080, 1440 (jamais plus haut que l'écran, proportions gardées, dimensions paires).
Aperçu : environ 480 px de large, 8 à 10 par seconde, même sans aucun flux. Le curseur de la souris est dans l'image.
Image immobile : continuer d'envoyer au moins 5 images/s pour que la qualité finisse de monter et que les nouveaux aient vite une image.

## crates/audio (canape-audio)
```rust
pub struct App { pub pid: u32, pub nom: String }        // programmes qui ont une session audio, sans doublon, Canapé exclu
pub fn apps() -> Vec<App>;
pub enum Choix { ToutSaufVocal, App(u32) }              // ToutSaufVocal : tout le son du PC sauf Discord et compagnie
pub struct Paquet { pub seq: u32, pub pts_us: u64, pub opus: bytes::Bytes }
pub enum Evenement { Paquet(Paquet), Niveau(f32) /* 0..1, ~5 par seconde */, Arret(String) }
pub struct Son;                                         // Drop = arrêt
impl Son { pub fn demarre(choix: Choix, sortie: impl Fn(Evenement) + Send + Sync + 'static) -> anyhow::Result<Son>;
           pub fn exclu(&self) -> Option<String>; }     // nom du vocal exclu en ce moment, s'il y en a un
```

## crates/input (canape-input)
```rust
pub fn manettes() -> Result<(), String>;                // Ok si ViGEmBus répond, sinon une phrase claire en français
pub struct Zone { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }   // écran partagé, pour la souris absolue
pub struct Commandes;                                   // une par invité ; Drop = tout relâché, manette débranchée
impl Commandes {
  pub fn new() -> Self;
  pub fn traite(&mut self, e: &serde_json::Value);      // jamais bloquant, jamais de panique
  pub fn clavier(&mut self, autorise: bool);            // false au départ ; relâche tout à chaque changement
  pub fn zone(&mut self, z: Zone);
  pub fn relache(&mut self);
}
```
Événements, mêmes noms que l'ancienne version : `{"t":"g","b":bits,"l":[lt,rt],"a":[lx,ly,rx,ry]}` manette (ordre "standard" du
navigateur), `{"t":"gx"}` débranchée, `{"t":"up"}` tout relâcher (clavier/souris), `{"t":"m","x","y"}` souris absolue 0..1,
`{"t":"r","x","y"}` relative, `{"t":"w","y"}` molette, `{"t":"b","b":bouton,"d":0|1}`, `{"t":"k","c":"KeyA","d":0|1}`.

## crates/net (canape-net), sur iroh
```rust
pub struct Reglages { pub max_invites: usize, pub local_seulement: bool /* tests : pas de relais ni de découverte publique */ }
pub enum DeInvite { Arrive { id: u32, nom: String }, Json { id: u32, v: serde_json::Value }, Manette { id: u32, v: serde_json::Value },
                    ImageCle { id: u32 }, Parti { id: u32 } }
pub struct Lien { pub rtt_ms: f32, pub direct: bool, pub mbps: f32 /* débit livré */, pub retard_ms: f32 /* file d'attente */, pub sature: bool }
#[derive(Clone)] pub struct Hote;
impl Hote {
  pub async fn demarre(r: Reglages) -> anyhow::Result<(Hote, tokio::sync::mpsc::Receiver<DeInvite>)>;
  pub fn code(&self) -> String;                         // les 8 caractères affichés
  pub fn invitation(&self) -> String;                   // texte à coller ailleurs, code compris
  pub fn json(&self, id: u32, v: &serde_json::Value);   // fiable, dans l'ordre
  pub fn video(&self, id: u32, cle: bool, morceau: bytes::Bytes);   // entête comprise ; jamais bloquant
  pub fn son(&self, id: u32, morceau: bytes::Bytes);
  pub fn lien(&self, id: u32) -> Option<Lien>;
  pub fn vire(&self, id: u32, raison: &str);
  pub async fn ferme(&self);
}
pub enum DeHote { Entre, Refuse(String), Json(serde_json::Value), Video(bytes::Bytes), Son(bytes::Bytes), Coupe(String) }
#[derive(Clone)] pub struct Invite;
impl Invite {
  pub async fn rejoint(invitation: &str, nom: &str, local_seulement: bool) -> anyhow::Result<(Invite, tokio::sync::mpsc::Receiver<DeHote>)>;
  pub fn json(&self, v: &serde_json::Value);            // fiable, dans l'ordre (clavier, souris, qualité voulue)
  pub fn manette(&self, v: &serde_json::Value);         // état complet, le dernier gagne ; renvoyé tant que non confirmé
  pub fn image_cle(&self);
  pub fn lien(&self) -> Option<Lien>;
  pub async fn ferme(&self);
}
pub fn trouve_invitation(texte: &str) -> Option<String>;   // retrouve l'invitation dans un message collé
```

## Interface <-> appli (WebSocket local) : crates/app et ui/
Page servie sur `http://127.0.0.1:<port>/<jeton>/`, WebSocket sur `/<jeton>/ws`. JSON en texte, vidéo/son/aperçu en binaire (format ci-dessus).

Interface -> appli
- `{type:"creer"}` ; `{type:"rejoindre",invitation,nom}` ; `{type:"quitter"}` (retour à l'accueil) ; `{type:"plein_ecran",on}` ; `{type:"presse"}` ; `{type:"copier"}` (invitation dans le presse-papiers)
- hôte : `{type:"ecran",on,id?}` ; `{type:"fps",v:30|60}` ; `{type:"max",res:720|1080|1440}` ; `{type:"son",on,source:"tout"|pid}` ; `{type:"kbm",id,on}` ; `{type:"virer",id}`
- invité : `{type:"want",res:720|1080|1440,codecs:[1,2,3]}` ; `{type:"input",e:{...}}` ; `{type:"image_cle"}` ; `{type:"stats",fps,decode_ms,retard_ms}` (1/s)

Appli -> interface
- `{type:"accueil",version,presse:invitation|null}` au branchement, et réponse à `presse`
- hôte : `{type:"hote",code,invitation,ecrans:[{id,nom,w,h,principal}],apps:[{pid,nom}],manettes:true|"message",codecs:[...]}` ;
  `{type:"viewer",id,nom,place,want}` ; `{type:"viewer-left",id}` ; `{type:"viewer-info",id,h,fps,mbps,rtt,direct,codec,sature,manette:bool}` (1/s) ; `{type:"manette",id}` (à chaque appui, 7/s max) ;
  `{type:"ecran",on,erreur?}` ; `{type:"son",on,exclu?,niveau?,erreur?}` ; `{type:"copie"}` ; `{type:"erreur",texte}`
- invité : `{type:"entre",nom}` ; `{type:"refus",texte}` ; `{type:"roster",you,list:[{id,nom,place}]}` ; `{type:"status",texte}` (pas d'image pour l'instant) ;
  `{type:"image",on:true}` ; `{type:"kbm",on}` ; `{type:"lien",rtt,direct,mbps}` (1/s) ; `{type:"coupe",texte}` ; `{type:"plein_ecran",on}`
Places : 5 sièges, le 2 (milieu) est l'hôte, les invités prennent 1, 3, 0, 4.

## Sécurité, à ne pas casser
- Rien n'entre sans l'invitation : identité de l'hôte (clé publique, donc chiffré de bout en bout) + code secret tiré au hasard à chaque
  session, comparé à temps constant, 5 essais puis 1 minute d'attente. Refus aussi quand c'est complet.
- Clavier et souris bloqués par défaut, à autoriser personne par personne, chez l'hôte.
- Serveur local : 127.0.0.1 seulement, jeton aléatoire, vérification de Host et Origin.
- Pseudos nettoyés (20 caractères, pas de caractères de contrôle), affichés avec `textContent`.

## Petites configs (ajouté en cours de route, demandé par l'utilisateur)
Les invités ont parfois un PC faible : vieux portable, puce Intel intégrée, 2 cœurs, 4 Go, écran 1366x768, Windows 10, wifi moyen.
Tout doit rester jouable chez eux. L'effort (jeu, capture, encodage) est chez l'hôte.
- Qualité « Auto » par défaut chez l'invité, plus Fluide (720p), Normale (1080p), Max (1440p). En Auto : jamais plus que ce que son écran
  affiche vraiment, 720p si H264 n'est pas décodé en matériel, puis on descend (1080 -> 720 -> 540, puis 30 images/s) si le décodage ne suit
  pas (images décodées < images reçues, file qui monte, retard), et on remonte prudemment.
- `want` devient `{type:"want",res:540|720|1080|1440,fps:30|60,codecs:[...]}` ; `codecs` ne contient que ce qui est décodé en matériel, H264 en dernier recours.
- `Cle` gagne un champ `demi: bool` : l'encodeur ne reçoit qu'une image sur deux (30 images/s quand la capture est à 60). Coût négligeable.
- Interface : mode léger automatique si l'affichage rame ou s'il n'y a pas de carte graphique (mêmes replis que prefers-reduced-transparency
  et prefers-reduced-motion : pas de backdrop-filter, pas de lampes animées). Rien d'animé derrière la vidéo. Peu de mémoire.
- L'exe doit démarrer sur Windows 10 (pas d'import direct d'une fonction qui n'existe que sous Windows 11).

## Version 0.2.0
- **Potes enregistrés** (`carnet.rs`, `%LOCALAPPDATA%\Canape\carnet.json`) : identités iroh gardées, secrètes ; un pote enregistré entre sans
  code, l'identité est prouvée par le chiffrement. `CANAPE_DOSSIER` change le dossier, `--local` ne garde rien.
- **Mise à jour depuis l'appli** (`maj.rs`, `net/signature.rs`, ALPN `canape-maj/1`) : l'hôte donne son exe aux invités plus anciens. Il est signé
  (88 octets à la fin) et vérifié avec `net/cle-publique.txt`. La clé privée est dans `~/.canape-signature` : ne jamais la
  partager ni la mettre dans le projet ; perdue, il faut renvoyer l'exe à la main. Publier une version : monter `version` dans
  `crates/app/Cargo.toml`, `bash compile.sh` (sans les dossiers de ce PC dans l'exe), `cargo build -p canape-net --example signe`, puis
  `target/debug/examples/signe.exe <clé> target/publie/release/canape.exe <version> ../Canape.exe`.
- **Qualité** (`ligne.rs`) : crans 720p30, 720p60, 1080p60, 1440p60. Un accroc isolé se rattrape en quelques secondes ; une vraie limite
  (ça recoince au même débit) est retentée prudemment. Les simulations de `cargo test -p canape ligne` en sont la preuve, à relancer à chaque retouche.
- **Réglages de l'hôte** (`regles.rs`, message `regles`) : débit total, places, potes enregistrés seulement, inactifs, son, H264, manettes Xbox ou PS4.
- **Manettes PlayStation** (`input/bus.rs`) : ViGEmBus ne sait imiter que la Xbox 360 et la DualShock 4, pas la DualSense. Une PS4 n'a pas de place
  XInput : elle est prête dès que le driver accepte son premier état.
- **Invités web** (`web.rs`, `ui/web.js`) : mêmes flux H264 que l'appli, envoyés en WebRTC direct (str0m, chiffré par Windows). Numéros à partir de
  `1 << 30`. Un deuxième petit serveur ne sert que la page des invités et `POST /offre` (code, freins par adresse, Host et Origin
  vérifiés, 64 Ko max) : l'interface de l'hôte n'y est pas. Le lien est un tunnel Cloudflare temporaire (`cloudflared` chez l'hôte seulement) ;
  l'image n'y passe jamais. Pas de relais : si la connexion directe échoue, il faut l'appli.
- Tests : `potes.py`, `fenetre.py`, `web.py` (`--tunnel` pour un vrai lien).
- Licences à citer si l'appli est publiée : str0m (MIT ou Apache-2.0), en plus d'opus-pure.
- 0.2.2 : plein écran des invités web sur téléphone. Safari sur iPhone ne le permet qu'à la balise vidéo (`webkitEnterFullscreen`).
- 0.2.3 : la limite d'une ligne s'apprend au premier blocage ; la connexion de chaque pote enregistré est retenue (`debit` dans le carnet) pour
  partir à la bonne qualité ; jusqu'à 1,5 fois le débit idéal quand ça passe et qu'ils sont deux au plus à distance (`AISANCE`, gain mesuré avec
  `mesure debits`) ; le navigateur dit ce qu'il reçoit vraiment (`recu`) ; `Cle.lent` : un encodage à part pour une ligne nettement plus lente.
  Test : `lent.py`.
- 0.2.4 : manette tactile des invités web (`ui/web.js`, `window.tactile`, lue par `app.js` comme une vraie manette) ; H264 en 4 tranches, qu'un PC sans
  puce vidéo décode sur 4 cœurs (mesuré avec `mesure tranches`), chacune lissée à part (`lissage: 2`, sinon tout repasse par un seul cœur) : -46 % en 1080p,
  0,1 point de VMAF. CAVLC essayé et jeté (-2 points). Canvas `willReadFrequently` et
  `desynchronized` essayés sans carte graphique : aucun gain une fois répétés ; joysticks vraiment au repos dès le branchement.
  Tests : `tactile.py`, `region.py`.
- 0.2.5 : faire de la place avant de rejoindre (`menage.rs`, messages `ouvertes` et `ferme`, fenêtre `#menage`) : l'invité voit ses applis ouvertes, toutes
  cochées, et doit cliquer. WM_CLOSE, puis TerminateProcess après 3 s. Avec ses droits à lui : ce qui est protégé (agents du lycée) reste ouvert et on le dit.
  Jamais touchés : Windows, Canapé, manettes, VPN, antivirus, accessibilité (`LAISSE`). L'hôte ne peut pas le demander. Pas sur le lien web.
  Avec `--local`, seules les fausses applis `canape-test…` sont visibles. Test : `menage.py`.
- 0.2.6 : chaque image part avec de quoi la réparer (`net/secours.rs`, Reed-Solomon, cases de 256 octets) dès qu'une ligne a perdu un paquet dans la
  dernière minute et que l'hôte est à plus de 6 ms. La quantité suit les pertes mesurées. L'invité arrête le flux avec `DEJA` dès qu'il a assez de cases.
  Seulement entre versions 0.2.6 ou plus. Mesuré avec `banc lignes 10 2` et `APPLI=0.2.6`. À quatre, l'image enrichie monte par paliers (`MARCHES`).
  Bilan de fin de partie (`bilan.rs`, message `bilan`) : il ne sort pas du PC de l'hôte.
  Mise à jour depuis GitHub (`maj.rs`) : au démarrage puis toutes les 3 h, l'appli lit `releases/latest` et propose la version signée ; rien n'est envoyé.
  La release doit s'appeler `vX.Y.Z` et contenir `Canape.exe`. `CANAPE_MAJ` : une autre page, pour les essais. Test : `maj.py`.
  Licences : `licences.py` refait `LICENCES-TIERCES.txt`.
