//! Les essais sur le vrai Windows. Le son est joué par ce même exe relancé à côté, à -64 dB et dans l'aigu : on ne l'entend pas.
//! Rien de ce qui est capté n'est enregistré : tout s'analyse en mémoire, et seulement au-dessus de 12 kHz.
//! cargo test -p canape-audio -- --ignored --nocapture --test-threads=1 essais::sinus
#![allow(clippy::chunks_exact_to_as_chunks)]
use crate::voie::maintenant;
use crate::*;
use opus_pure::OpusDecoder;
use std::f64::consts::TAU;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread::sleep;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

const MS: Duration = Duration::from_millis(1);
const FORCE: f64 = 3e-4;
const VOCAL: &str = "canape-faux-vocal.exe";
const JOUEUR: [&str; 4] = ["--ignored", "--exact", "essais::joueur", "--nocapture"];

fn dossier() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tmp/audio")
}

/// Un programme à part, qui joue des notes. Il passe par un relais qui se ferme aussitôt :
/// sinon il compterait comme lancé par "Canapé".
struct Joueur(u32, Poignee);
impl Joueur {
    /// `flux` : "départ en ms, force, durée en s, notes...", séparés par des points-virgules.
    /// Avec un `nom`, c'est un faux Discord : un programme muet, et un deuxième, lancé par lui, qui joue.
    fn lance(flux: &str, nom: Option<&str>) -> Joueur {
        let mut exe = std::env::current_exe().unwrap();
        if let Some(n) = nom {
            std::fs::create_dir_all(dossier()).unwrap();
            std::fs::copy(&exe, dossier().join(n)).unwrap();
            exe = dossier().join(n);
        }
        let mut relais = Command::new(exe).args(JOUEUR).env("CANAPE_RELAIS", "1").env("CANAPE_FLUX", flux)
            .env("CANAPE_FAMILLE", if nom.is_some() { "1" } else { "" }).stdout(Stdio::piped()).spawn().unwrap();
        // ligne par ligne : le joueur hérite du tuyau, la fin n'arrive que quand il a fini de jouer
        let mut lignes = BufReader::new(relais.stdout.take().unwrap()).lines().map_while(Result::ok);
        let pid = lignes.find_map(|l| l.split("PID=").nth(1)?.split(';').next()?.parse().ok()).expect("pas de joueur");
        relais.wait().unwrap();
        Joueur(pid, Poignee::guette(pid).unwrap())
    }
    fn attends_fin(&self) {
        attends(&[self.1.0], MS * 20_000).expect("le joueur ne s'arrête pas");
    }
}

/// N'est pas un essai : c'est le programme qui joue.
#[test]
#[ignore]
#[allow(clippy::zombie_processes)] // le relais se ferme sans attendre le joueur, c'est le but
fn joueur() {
    let Ok(v) = std::env::var("CANAPE_FLUX") else { return };
    if std::env::var("CANAPE_RELAIS").is_ok() {
        let e = Command::new(std::env::current_exe().unwrap()).args(JOUEUR).env_remove("CANAPE_RELAIS")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        return println!("PID={};", e.id());
    }
    if std::env::var("CANAPE_FAMILLE").is_ok_and(|v| v == "1") {
        assert!(Command::new(std::env::current_exe().unwrap()).args(JOUEUR).env_remove("CANAPE_FAMILLE").status().unwrap().success());
        return;
    }
    let l: Vec<_> = v.split(';').map(|f| f.split(' ').map(|x| x.parse::<f64>().unwrap()).collect::<Vec<_>>())
        .map(|f| std::thread::spawn(move || { sleep(MS * f[0] as u32); joue(f[1], f[2], &f[3..]) })).collect();
    l.into_iter().for_each(|t| t.join().unwrap());
}

fn joue(force: f64, secondes: f64, notes: &[f64]) {
    assert!(force * notes.len() as f64 <= 0.002); // jamais fort
    let (_com, total) = (Com::new(), (secondes * 48e3) as usize);
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let c: IAudioClient = e.GetDefaultAudioEndpoint(eRender, eConsole).unwrap().Activate(CLSCTX_ALL, None).unwrap();
        let f = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16, nChannels: 2, nSamplesPerSec: 48_000, nAvgBytesPerSec: 384_000, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 1_000_000, 0, &f, None).unwrap();
        let r: IAudioRenderClient = c.GetService().unwrap();
        let (taille, mut i) = (c.GetBufferSize().unwrap(), 0usize);
        c.Start().unwrap();
        while i < total {
            let n = taille - c.GetCurrentPadding().unwrap();
            if n == 0 {
                sleep(MS * 5);
                continue;
            }
            for t in std::slice::from_raw_parts_mut(r.GetBuffer(n).unwrap() as *mut f32, n as usize * 2).chunks_exact_mut(2) {
                let bord = (i.min(total.saturating_sub(i)) as f64 / 960.).min(1.);
                // à gauche seulement : un effet de surround mélangerait les deux côtés
                (t[0], t[1]) = ((notes.iter().map(|f| (TAU * f * i as f64 / 48e3).sin()).sum::<f64>() * force * bord) as f32, 0.);
                i += 1;
            }
            r.ReleaseBuffer(n, 0).unwrap();
            sleep(MS * 10);
        }
        sleep(MS * 120);
        c.Stop().unwrap();
    }
}

/// Force et phase d'une note dans un bout de son (à gauche).
fn note(s: &[f32], f: f64) -> (f64, f64) {
    let (mut re, mut im) = (0., 0.);
    for (i, t) in s.chunks_exact(2).enumerate() {
        let a = TAU * f * i as f64 / 48e3;
        re += t[0] as f64 * a.cos();
        im -= t[0] as f64 * a.sin();
    }
    let n = s.len() as f64 / 4.;
    ((re / n).hypot(im / n), im.atan2(re))
}

/// Un signal qui ne sonne jamais (pour attendre même sans capture).
fn tictac() -> &'static Signal {
    static S: std::sync::OnceLock<Signal> = std::sync::OnceLock::new();
    S.get_or_init(|| Signal::new(false).unwrap())
}

/// Le jeu : deux notes à 100 Hz d'écart, qui font un nombre entier de tours en 10 ms. Et le vocal.
const JEU: [f64; 2] = [14_000., 14_100.];
const VOIX: f64 = 16_000.;

/// Ne garde que ce qui est au-dessus de 12 kHz : le vrai son du PC gênerait, et il ne nous regarde pas.
fn aigus(s: &[f32]) -> Vec<f32> {
    let h: Vec<f64> = (-100i32..=100).map(|i| {
        let x = i as f64;
        let hann = 0.5 + 0.5 * (x * TAU / 202.).cos();
        hann * if i == 0 { 0.5 } else { -(TAU * 0.25 * x).sin() / (TAU / 2. * x) }
    }).collect();
    (0..s.len() / 2).flat_map(|n| {
        let v: f64 = h.iter().enumerate().map(|(k, h)| (n + k).checked_sub(100).and_then(|i| s.get(i * 2)).map_or(0., |v| *v as f64 * h)).sum();
        [v as f32, 0.]
    }).collect()
}

/// `s` commence à `debut` (100 ns depuis le lancement du jeu). Rend la force du jeu par 10 ms.
fn analyse(nom: &str, s: &[f32], debut: i64) -> Vec<f64> {
    let s = &aigus(s);
    let quand = |i: usize| debut as f64 / 1e7 + i as f64 / 100.;
    println!("{nom}, depuis {:.2} s", quand(0));
    for (quoi, f) in [("jeu", JEU[0]), ("vocal", VOIX)] {
        println!("  {quoi}, force x1e6 par 100 ms : {:?}", s.chunks_exact(9_600).map(|b| (note(b, f).0 * 1e6).round() as i32).collect::<Vec<_>>());
    }
    // la phase ne bouge pas s'il ne manque aucun échantillon ; le décalage se lit sans ambiguïté jusqu'à 5 ms
    let forces: Vec<f64> = s.chunks_exact(960).map(|b| note(b, JEU[0]).0).collect();
    let mediane = { let mut v = forces.clone(); v.sort_by(f64::total_cmp); v[v.len() / 2] };
    let (mut avant, mut nb) = (None::<[f64; 2]>, 0);
    for (i, b) in s.chunks_exact(960).enumerate() {
        let n = JEU.map(|f| note(b, f));
        let pc = n[0].0 / mediane * 100.;
        let glisse = avant.map_or(0., |a| {
            let d = [0, 1].map(|k| (n[k].1 - a[k] + TAU * 1.5).rem_euclid(TAU) - TAU / 2.);
            if d.iter().all(|d| d.abs() < 0.15) { 0. } else { ((d[1] - d[0] + TAU * 1.5).rem_euclid(TAU) - TAU / 2.) / (TAU * 100.) * 1e3 }
        });
        if !(70. ..140.).contains(&pc) || glisse != 0. {
            nb += 1;
            if nb < 25 { println!("  à {:.2} s : force {pc:.0} %, glisse de {glisse:.3} ms", quand(i)) }
        }
        avant = (pc > 30.).then_some(n.map(|n| n.1));
    }
    println!("  {nb} trames anormales sur {}", forces.len());
    forces
}

/// Un "jeu" joue 7,5 s ; il ouvre un deuxième flux (muet) au milieu, ce qui coupe la capture de Windows.
/// Un faux vocal se lance, parle, puis se ferme.
#[test]
#[ignore]
fn sinus() {
    let _com = Com::new();
    let t0 = maintenant();
    let jeu = Joueur::lance(&format!("0 {FORCE} 7.5 {} {};1500 0 0.5 3000", JEU[0], JEU[1]), None);
    let liste = loop {
        let l = apps();
        if l.iter().any(|x| x.pid == jeu.0) { break l }
        assert!(maintenant() - t0 < 30_000_000, "le joueur n'apparaît pas dans apps()");
        sleep(MS * 20);
    };
    println!("apps() : {} programmes, le joueur s'appelle {:?}", liste.len(), liste.iter().find(|x| x.pid == jeu.0).unwrap().nom);
    sleep(MS * 300); // le temps que les effets de Windows se calment
    let fini = move || maintenant() - t0 > 72_000_000;

    // 1. le jeu seul, de bout en bout, paquets Opus compris
    let recu: Arc<Mutex<Vec<(i64, Evenement)>>> = Default::default();
    let (r, t) = (recu.clone(), Instant::now());
    let son = Son::demarre(Choix::App(jeu.0), move |e| r.lock().unwrap().push((maintenant(), e))).unwrap();
    println!("App(jeu) démarré en {:.1} ms", t.elapsed().as_secs_f64() * 1e3);

    // 2. tout sauf le vocal, avec la vraie vigie, avant l'encodeur
    let pid = jeu.0;
    let tout = std::thread::spawn(move || {
        let (_com, _priorite) = (Com::new(), Priorite::audio());
        let p = Arc::new(Partage { stop: Signal::new(true).unwrap(), ordre: Signal::new(false).unwrap(), casse: Signal::new(false).unwrap(), exclu: Mutex::new(None) });
        let ((ordres, recus), (pret, attend)) = (mpsc::channel(), mpsc::sync_channel(1));
        let q = p.clone();
        let v = std::thread::spawn(move || vigie(&q, Choix::ToutSaufVocal, &[(VOCAL, "Faux vocal")], ordres, pret));
        attend.recv().unwrap().unwrap();
        let (mut voies, mut l, mut exclu) = (Voies::default(), vec![], None);
        while !fini() {
            attends(&voies.signaux().collect::<Vec<_>>().into_iter().chain([p.ordre.0]).collect::<Vec<_>>(), MS * 10);
            while let Ok(o) = recus.try_recv() {
                match o { Ordre::Voie(c) => voies.ajoute(c), Ordre::Fin(t) => panic!("{t}") }
            }
            voies.remplis().unwrap();
            while let Some(t) = voies.prochaine() { l.push((maintenant(), t)) }
            let e = p.exclu.lock().unwrap().clone();
            if e != exclu {
                println!("à {:.2} s : exclu {e:?}", (maintenant() - t0) as f64 / 1e7);
                exclu = e;
            }
        }
        p.stop.sonne();
        v.join().unwrap();
        l
    });

    // 3. une nouvelle capture du jeu toutes les 400 ms, pour voir si le passage de l'une à l'autre s'entend
    let (envoie, nouvelles) = mpsc::channel();
    std::thread::spawn(move || {
        let _com = Com::new();
        while !fini() && envoie.send(Capteur::ouvre(Cible::Seul(pid)).unwrap()).is_ok() {
            sleep(MS * 400);
        }
    });
    let bascules = std::thread::spawn(move || {
        let (_com, _priorite) = (Com::new(), Priorite::audio());
        let (mut voies, mut l) = (Voies::default(), vec![]);
        while !fini() {
            while let Ok(c) = nouvelles.try_recv() { voies.ajoute(c) }
            attends(&voies.signaux().chain([tictac().0]).collect::<Vec<_>>(), MS * 10);
            voies.remplis().unwrap();
            while let Some(t) = voies.prochaine() { l.push((maintenant(), t)) }
        }
        l
    });

    // 4 et 5. captures nues : tout sauf le jeu, et le jeu seul pour voir ce que Windows coupe vraiment
    let nus = [Capteur::ouvre(Cible::Sauf(pid)).unwrap(), Capteur::ouvre(Cible::Seul(pid)).unwrap()];
    let (mut brut, mut suite) = ([vec![], vec![]], [0i64; 2]);
    let mut vocal = None;
    while !fini() {
        sleep(MS * 10);
        for (k, c) in nus.iter().enumerate() {
            c.lis(|m| {
                let (h, nom) = (m.heure.unwrap() as i64, ["Sauf(jeu)", "Seul(jeu)"][k]);
                if suite[k] != 0 && (h - suite[k]).abs() > 1_000 { println!("à {:.2} s : Windows saute {:.2} ms dans {nom}", (h - t0) as f64 / 1e7, (h - suite[k]) as f64 / 1e4) }
                suite[k] = h + m.trames as i64 * 10_000_000 / 48_000;
                if m.son.is_empty() { brut[k].resize(brut[k].len() + m.trames * 2, 0.) } else { brut[k].extend(m.son) }
            }).unwrap();
        }
        if vocal.is_none() && maintenant() - t0 > 26_000_000 {
            vocal = Some(std::thread::spawn(|| Joueur::lance(&format!("0 {FORCE} 2.3 {VOIX}"), Some(VOCAL)).attends_fin()));
        }
    }
    let (tout, bascules) = (tout.join().unwrap(), bascules.join().unwrap());
    jeu.attends_fin();
    let _ = vocal.unwrap().join();
    sleep(MS * 300);
    let _ = std::fs::remove_dir_all(dossier());

    let l = recu.lock().unwrap();
    let p: Vec<_> = l.iter().filter_map(|(t, e)| if let Evenement::Paquet(p) = e { Some((*t, p)) } else { None }).collect();
    assert!(p.windows(2).all(|w| w[1].1.seq == w[0].1.seq + 1 && w[1].1.pts_us > w[0].1.pts_us));
    let mut d = OpusDecoder::new(48_000, 2).unwrap();
    let mut s = vec![0f32; p.len() * 960];
    for (p, s) in p.iter().zip(s.chunks_exact_mut(960)) {
        assert_eq!(d.decode(&p.1.opus, 480, s).unwrap(), 480);
    }
    let ages = |mut v: Vec<i64>| { v.sort(); let ms = |i: usize| v[i] as f64 / 1e4; format!("médiane {:.1} ms, 99 % {:.1} ms, max {:.1} ms", ms(v.len() / 2), ms(v.len() * 99 / 100), ms(v.len() - 1)) };
    println!("App(jeu) : {} paquets, {:.0} kb/s, du début de la trame à la sortie : {}", p.len(), p.iter().map(|p| p.1.opus.len()).sum::<usize>() as f64 * 8. / p.len() as f64 / 10.,
        ages(p.iter().map(|p| p.0 - p.1.pts_us as i64 * 10).collect()));
    println!("  sauts de pts_us : {:?}", p.windows(2).filter(|w| w[1].1.pts_us - w[0].1.pts_us > 10_300).map(|w| (w[1].1.pts_us - w[0].1.pts_us) as f64 / 1e3).collect::<Vec<_>>());
    println!("  {} niveaux ; arrêt : {:?}", l.iter().filter(|x| matches!(x.1, Evenement::Niveau(_))).count(), l.iter().find_map(|(t, e)| if let Evenement::Arret(s) = e { Some((s.clone(), (*t - t0) as f64 / 1e7)) } else { None }));
    analyse("App(jeu), relu depuis Opus", &s, p[0].1.pts_us as i64 * 10 - t0);
    for (nom, l) in [("ToutSaufVocal", tout), ("bascules", bascules)] {
        println!("{nom} : du début de la trame à la sortie : {}", ages(l.iter().map(|(t, x)| t - x.heure).collect()));
        analyse(nom, &l.iter().flat_map(|x| x.1.son).collect::<Vec<_>>(), l[0].1.heure - t0);
    }
    let v = aigus(&brut[0]);
    println!("Sauf(jeu), le jeu, force x1e6 par 100 ms : {:?}", v.chunks_exact(9_600).map(|b| (note(b, JEU[0]).0 * 1e6).round() as i32).collect::<Vec<_>>());
    let t = Instant::now();
    drop(l);
    drop(son);
    println!("arrêt en {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
}

/// Discord a plusieurs programmes, et ce n'est pas le premier qui joue. C'est pourtant lui qu'il faut viser.
#[test]
#[ignore]
fn famille() {
    let _com = Com::new();
    let tete = Joueur::lance(&format!("0 {FORCE} 3 {VOIX}"), Some(VOCAL));
    sleep(MS * 600);
    let nous = VOCAL.trim_end_matches(".exe");
    let l: Vec<_> = apps().into_iter().filter(|a| a.nom.contains(nous) || a.pid == tete.0).collect();
    let joueurs: Vec<_> = programmes::sessions().unwrap().into_iter().map(|s| s.0).filter(|p| programmes::nom(*p).is_some_and(|n| n.contains(nous))).collect();
    println!("premier : {}, celui qui joue : {joueurs:?}, apps() : {l:?}", tete.0);
    assert!(joueurs.len() == 1 && joueurs[0] != tete.0);
    assert!(l.len() == 1 && l[0].pid == tete.0);
    assert_eq!(programmes::vocal(&[(VOCAL, "Faux vocal")], None), Some((tete.0, "Faux vocal")));

    let cibles = [Cible::Seul(tete.0), Cible::Sauf(std::process::id()), Cible::Sauf(tete.0)];
    let c = cibles.map(|c| Capteur::ouvre(c).unwrap());
    let mut sons = [vec![], vec![], vec![]];
    let t = Instant::now();
    while t.elapsed() < MS * 1500 {
        sleep(MS * 10);
        for (c, s) in c.iter().zip(&mut sons) {
            c.lis(|m| if m.son.is_empty() { s.resize(s.len() + m.trames * 2, 0f32) } else { s.extend(m.son) }).unwrap();
        }
    }
    let forces = sons.map(|s| aigus(&s).chunks_exact(9_600).skip(2).map(|b| (note(b, VOIX).0 * 1e6).round() as i32).collect::<Vec<_>>());
    for (c, f) in cibles.iter().zip(&forces) {
        println!("{c:?} : force x1e6 par 100 ms {f:?}");
    }
    let milieu = |f: &[i32]| { let mut v = f.to_vec(); v.sort(); v[v.len() / 2] };
    assert!(milieu(&forces[0]) > 10 && milieu(&forces[1]) > 10 && milieu(&forces[2]) <= 2);
    tete.attends_fin();
    sleep(MS * 300);
    let _ = std::fs::remove_dir_all(dossier());
}

/// 1 s de son, 1,5 s de silence, 1 s de son : rien ne part pendant le silence, et ça reprend net.
#[test]
#[ignore]
fn silence() {
    let jeu = Joueur::lance(&format!("300 {FORCE} 1 {n} {m};2900 {FORCE} 1 {n} {m}", n = JEU[0], m = JEU[1]), None);
    let recu: Arc<Mutex<Vec<(i64, Evenement)>>> = Default::default();
    let r = recu.clone();
    let son = Son::demarre(Choix::App(jeu.0), move |e| r.lock().unwrap().push((maintenant(), e))).unwrap();
    jeu.attends_fin();
    sleep(MS * 100);
    drop(son);
    let l = recu.lock().unwrap();
    let p: Vec<_> = l.iter().filter_map(|(_, e)| if let Evenement::Paquet(p) = e { Some(p) } else { None }).collect();
    let mut d = OpusDecoder::new(48_000, 2).unwrap();
    let mut s = vec![0f32; p.len() * 960];
    for (p, s) in p.iter().zip(s.chunks_exact_mut(960)) {
        assert_eq!(d.decode(&p.opus, 480, s).unwrap(), 480);
    }
    let s = aigus(&s);
    let forces: Vec<i32> = s.chunks_exact(960).map(|b| (note(b, JEU[0]).0 * 1e6).round() as i32).collect();
    println!("{} paquets, seq {} à {}", p.len(), p[0].seq, p[p.len() - 1].seq);
    for (i, w) in p.windows(2).enumerate() {
        assert_eq!(w[1].seq, w[0].seq + 1);
        if w[1].pts_us - w[0].pts_us > 11_000 {
            println!("pause de {} ms après {} paquets, force x1e6 par 10 ms autour : {:?} | {:?}", (w[1].pts_us - w[0].pts_us) / 1000, i + 1, &forces[i.saturating_sub(24)..=i], &forces[i + 1..i + 9]);
        }
    }
    let niveaux: Vec<f32> = l.iter().filter_map(|(_, e)| if let Evenement::Niveau(n) = e { Some(*n) } else { None }).collect();
    println!("niveaux x1e6 : {:?}", niveaux.iter().map(|n| (n * 1e6) as i32).collect::<Vec<_>>());
    println!("{} évènements en tout, arrêt : {:?}", l.len(), l.iter().find_map(|(_, e)| if let Evenement::Arret(s) = e { Some(s.clone()) } else { None }));
}

/// Le temps de processeur de toute la crate pendant que ça tourne (à lancer avec --release).
#[test]
#[ignore]
fn cout() {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let temps = || unsafe {
        let mut t = [FILETIME::default(); 4];
        let [a, b, k, u] = &mut t;
        GetProcessTimes(GetCurrentProcess(), a, b, k, u).unwrap();
        [t[2], t[3]].iter().map(|t| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64).sum::<u64>() as f64 / 1e7
    };
    let jeu = Joueur::lance(&format!("0 {FORCE} 6 {} {}", JEU[0], JEU[1]), None);
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for choix in [Choix::App(jeu.0), Choix::ToutSaufVocal] {
        let m = n.clone();
        let son = Son::demarre(choix, move |e| if let Evenement::Paquet(_) = e { m.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }).unwrap();
        sleep(MS * 500);
        n.store(0, std::sync::atomic::Ordering::Relaxed);
        let (c, t) = (temps(), Instant::now());
        sleep(MS * 2000);
        println!("{choix:?} : {:.2} % d'un coeur, {} paquets en {:.2} s", (temps() - c) / t.elapsed().as_secs_f64() * 100., n.load(std::sync::atomic::Ordering::Relaxed), t.elapsed().as_secs_f64());
        drop(son);
    }
    jeu.attends_fin();
}

/// Sans aucun son : qui est là, et combien de temps ça prend.
#[test]
#[ignore]
fn programmes_vus() {
    let t = Instant::now();
    let l = apps();
    println!("{} programmes avec du son en {:.1} ms", l.len(), t.elapsed().as_secs_f64() * 1e3);
    assert!(l.iter().all(|a| !a.nom.is_empty() && a.pid != std::process::id()));
    let _com = Com::new();
    let t = Instant::now();
    let v = programmes::vocal(VOCAUX, None);
    for _ in 0..9 {
        assert_eq!(programmes::vocal(VOCAUX, v.map(|v| v.0)), v);
    }
    println!("vocal : {v:?} en {:.1} ms", t.elapsed().as_secs_f64() * 1e2);
    for pid in [0, 0xFFFF_FFF0] {
        println!("App({pid}) : {:?}", Son::demarre(Choix::App(pid), |_| {}).err().map(|e| e.to_string()));
    }
}

/// Démarrer et arrêter en boucle, même depuis la sortie elle-même, sans rien laisser traîner.
#[test]
#[ignore]
fn vingt_demarrages() {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let poignees = || {
        let mut n = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) }.unwrap();
        n
    };
    let (mut debut, mut pire) = (0, 0f64);
    for i in 0..23 {
        if i == 3 {
            sleep(MS * 300); // les premiers tours chargent des DLL
            debut = poignees();
        }
        let choix = if i & 1 == 0 { Choix::ToutSaufVocal } else { Choix::App(std::process::id()) };
        let s = Son::demarre(choix, |_| {}).unwrap();
        sleep(MS * (i * 13 % 60));
        let t = Instant::now();
        drop(s);
        pire = pire.max(t.elapsed().as_secs_f64() * 1e3);
    }
    let garde: Arc<Mutex<Option<Son>>> = Default::default();
    let g = garde.clone();
    let s = Son::demarre(Choix::ToutSaufVocal, move |_| drop(g.lock().unwrap().take())).unwrap();
    *garde.lock().unwrap() = Some(s);
    sleep(MS * 500);
    assert!(garde.lock().unwrap().is_none(), "pas arrêté depuis la sortie");
    println!("poignées de Windows : {debut} -> {}, arrêt le plus long : {pire:.1} ms", poignees());
}

/// Le vrai encodeur, relu par ffmpeg (libopus) : un accord de synthèse, donc rien de privé sur le disque.
#[test]
#[ignore]
fn relu_par_ffmpeg() {
    let mut e = Encodeur::new().unwrap();
    let son = |i: usize| {
        let t = i as f64 / 48e3;
        let v = |f: f64, d: f64| (TAU * f * t).sin() * 0.12 * (-((t * d).fract() * 4.)).exp();
        [(v(220., 2.) + v(554.4, 3.) + v(1760., 5.)) as f32, (v(220., 2.) + v(659.3, 3.) + v(3520., 7.)) as f32]
    };
    let n = 1000;
    let tete = opus_pure::OpusHead::for_encoder(&e.enc, 48_000);
    let avance = tete.pre_skip as usize;
    let mut w = opus_pure::OggOpusWriter::new(Vec::new(), tete).unwrap();
    let (mut temps, mut octets) = (vec![], 0);
    for k in 0..n {
        let mut t = Trame { heure: k * 100_000, son: [0.; 960] };
        for (i, x) in t.son.chunks_exact_mut(2).enumerate() { x.copy_from_slice(&son(k as usize * 480 + i)) }
        let d = Instant::now();
        let p = e.passe(t).unwrap();
        temps.push(d.elapsed().as_secs_f64() * 1e6);
        octets += p.opus.len();
        w.write_packet(&p.opus).unwrap();
    }
    temps.sort_by(f64::total_cmp);
    std::fs::create_dir_all(dossier()).unwrap();
    let f = dossier().join("accord.opus");
    std::fs::write(&f, w.finish().unwrap()).unwrap();
    let s = Command::new("ffmpeg").args(["-v", "error", "-c:a", "libopus", "-i"]).arg(&f).args(["-f", "f32le", "-ac", "2", "-ar", "48000", "-"]).output().unwrap();
    assert!(s.status.success() && s.stderr.is_empty(), "{}", String::from_utf8_lossy(&s.stderr));
    let s: Vec<f32> = s.stdout.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    let (mut sig, mut err) = (0f64, 0f64);
    for (i, t) in s.chunks_exact(2).enumerate().skip(480) {
        for (a, b) in son(i).iter().zip(t) {
            sig += (*a as f64).powi(2);
            err += (*a - *b).powi(2) as f64;
        }
    }
    println!("{n} paquets, {:.1} kb/s, {} échantillons relus, avance {avance}, signal/erreur {:.1} dB, encodage médiane {:.0} us, max {:.0} us", octets as f64 * 8. / n as f64 / 10.,
        s.len() / 2, 10. * (sig / err).log10(), temps[temps.len() / 2], temps[temps.len() - 1]);
    let _ = std::fs::remove_dir_all(dossier());
}
