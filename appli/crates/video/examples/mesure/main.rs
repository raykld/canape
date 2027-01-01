//! Les mesures de l'image. Rien ne s'affiche, et une vraie capture d'écran ne sert qu'à compter : rien n'est gardé.
//!   mesure direct mire|ecran|curseur <secondes> <fps> h264:1440:20000000,hevc:1080:12000000 [--fichiers dossier] [--mf]
//!     (« :demi » après un débit : une image sur deux)
//!   mesure charge <secondes>     occupe toute la carte (à lancer à côté, pour mesurer dans les pires conditions)
//!   mesure vie [--mf]                  débit, flux et cadence changés en marche, images clés, 20 démarrages d'affilée
//!   mesure arrivees [--mf]        l'image des autres saute-t-elle quand un nouveau flux s'ouvre ?
//!   mesure debits <dossier>        ce que gagne l'image quand on lui donne plus de débit (même besoins)
//!   mesure tranches <dossier>      H264 en 1 puis 4 tranches, lissage dans la tranche, CAVLC : fichiers à comparer avec ffmpeg
//!   mesure qualite <dossier>      contre ffmpeg *_nvenc sur la même mire (ffmpeg dans le PATH, 2 Go libres)
use anyhow::{Context, Result, bail};
use canape_video::{banc::*, *};

mod point;

use std::collections::BTreeMap;
use std::io::Write;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Suivi {
    lat: Vec<u32>,
    age: Vec<u32>, // affichage par Windows -> bits prêts
    pts: Vec<u64>,
    pris: Vec<u64>,
    tailles: Vec<usize>,
    cles: Vec<usize>,
    flux: Vec<u32>,
    seq: u32,
    index: String, // une ligne par image : octets, clé ou non, pts
    trous: u32,
    chaine: String,
    dims: (u16, u16),
    data: Vec<u8>,
}

#[derive(Default)]
struct Tout {
    par_cle: BTreeMap<(u32, u8, bool), Suivi>,
    apercus: u32,
    apercu: (u16, u16, usize),
    arrets: Vec<String>,
    garde: bool,
}

type Partage = Arc<Mutex<Tout>>;

fn note(t: &Partage, e: Evenement) {
    let ici = maintenant();
    let mut t = t.lock().unwrap();
    let garde = t.garde;
    match e {
        Evenement::Image(i) => {
            let s = t.par_cle.entry((i.cle.hauteur, i.cle.codec as u8, i.cle.demi)).or_default();
            if s.flux.last() != Some(&i.flux) {
                s.flux.push(i.flux);
                s.trous += (i.seq != 0 || !i.image_cle) as u32;
            } else {
                s.trous += (i.seq != s.seq + 1 || Some(&i.pts_us) <= s.pts.last()) as u32;
            }
            s.seq = i.seq;
            s.lat.push(i.encode_us);
            s.age.push(ici.saturating_sub(i.pts_us) as u32);
            s.pts.push(i.pts_us);
            s.pris.push(ici - i.encode_us as u64);
            s.tailles.push(i.data.len());
            s.index += &format!("{} {} {}\n", i.data.len(), i.image_cle as u8, i.pts_us);
            s.dims = (i.w, i.h);
            if i.image_cle {
                s.cles.push(i.data.len());
                s.chaine = chaine_codec(i.cle.codec, &i.data).unwrap_or("ILLISIBLE".into());
            }
            if garde {
                s.data.extend_from_slice(&i.data);
            }
        }
        Evenement::Apercu { w, h, rgba } => {
            t.apercus += 1;
            t.apercu = (w, h, rgba.len());
        }
        Evenement::Arret(m) => t.arrets.push(m),
    }
}

fn nom(c: u8) -> &'static str {
    ["", "h264", "hevc", "av1"][c as usize]
}

fn codec(n: &str) -> Result<Codec> {
    Ok(match n {
        "h264" => Codec::H264,
        "hevc" => Codec::Hevc,
        "av1" => Codec::Av1,
        _ => bail!("codec {n} ?"),
    })
}

fn liste(l: &str) -> Result<Vec<Reglage>> {
    l.split(',')
        .filter(|x| !x.is_empty())
        .map(|x| {
            let p: Vec<&str> = x.split(':').collect();
            Ok(Reglage { cle: Cle { codec: codec(p[0])?, hauteur: p.get(1).context("hauteur ?")?.parse()?, demi: p.get(3) == Some(&"demi"), lent: false }, debit: p.get(2).context("débit ?")?.parse()? })
        })
        .collect()
}

fn pour(v: &[u32], p: usize) -> f64 {
    let mut v = v.to_vec();
    v.sort_unstable();
    v.get((v.len() * p / 100).min(v.len().saturating_sub(1))).map_or(0.0, |x| *x as f64 / 1e3)
}

fn moy(v: &[u32]) -> f64 {
    v.iter().map(|x| *x as f64).sum::<f64>() / v.len().max(1) as f64 / 1e3
}

fn bilan(t: &Partage, reglages: &[Reglage]) {
    let t = t.lock().unwrap();
    for ((h, c, demi), s) in &t.par_cle {
        let n = s.pts.len();
        if n < 3 {
            println!("  {}p {} : {n} images seulement", h, nom(*c));
            continue;
        }
        // régularité : écart entre deux captures (et non entre deux affichages, qui dépend du jeu)
        let duree = (s.pts[n - 1] - s.pts[0]) as f64 / 1e6;
        let ecarts: Vec<u32> = s.pris.windows(2).map(|p| (p[1] - p[0]) as u32).collect();
        let m = moy(&ecarts);
        let gigue = (ecarts.iter().map(|e| (*e as f64 / 1e3 - m).powi(2)).sum::<f64>() / ecarts.len() as f64).sqrt();
        let octets: usize = s.tailles[1..].iter().sum();
        let voulu = reglages.iter().find(|r| r.cle.hauteur == *h && r.cle.codec as u8 == *c && r.cle.demi == *demi).map_or(0.0, |r| r.debit as f64 / 1e6);
        println!(
            "  {}x{} {} : {:.1} images/s (écart-type {gigue:.2} ms, max {:.1}), {:.2} Mb/s pour {voulu:.1}, capture->bits moy {:.2} p50 {:.2} p99 {:.2} max {:.2} ms, affichage->bits moy {:.2} p99 {:.2} ms, clés {:?} o, normale moy {} max {} o, flux {}, trous {}, {}",
            s.dims.0, s.dims.1, nom(*c), (n - 1) as f64 / duree, pour(&ecarts, 100), octets as f64 * 8.0 / duree / 1e6,
            moy(&s.lat), pour(&s.lat, 50), pour(&s.lat, 99), pour(&s.lat, 100), moy(&s.age), pour(&s.age, 99),
            &s.cles[..s.cles.len().min(4)], octets / (n - 1), s.tailles[2..].iter().max().unwrap_or(&0), s.flux.len(), s.trous, s.chaine
        );
    }
    println!("  aperçu : {} images {:?}, arrêts {:?}", t.apercus, t.apercu, t.arrets);
}

fn direct(a: &[String]) -> Result<()> {
    let source = match a[0].as_str() {
        "mire" => Source::Mire { w: 2560, h: 1440 },
        _ => Source::Ecran(ecrans()?.into_iter().find(|e| e.principal).context("pas d'écran")?.id),
    };
    let (secondes, fps): (f64, u32) = (a[1].parse()?, a[2].parse()?);
    let reglages = liste(a.get(3).map_or("", |x| x))?;
    let fichiers = a.iter().position(|x| x == "--fichiers").and_then(|i| a.get(i + 1));
    if fichiers.is_some() && a[0] != "mire" {
        bail!("on ne garde jamais l'image d'un vrai écran");
    }
    let t: Partage = Default::default();
    t.lock().unwrap().garde = fichiers.is_some();
    let _anime = (a[0] == "curseur").then(point::Point::new);
    let t2 = t.clone();
    let m = if a.iter().any(|x| x == "--mf") { Moteur::MediaFoundation } else { Moteur::Auto };
    let c = Capture::demarre_avec(source, fps, m, move |e| note(&t2, e))?;
    c.flux(&reglages);
    std::thread::sleep(Duration::from_secs_f64(secondes));
    drop(c);
    bilan(&t, &reglages);
    if let Some(d) = fichiers {
        for ((h, c, _), s) in &t.lock().unwrap().par_cle {
            std::fs::write(format!("{d}/{}_{h}.{}", nom(*c), EXT[*c as usize]), &s.data)?;
            std::fs::write(format!("{d}/{}_{h}.txt", nom(*c)), format!("{}\n{}", s.chaine, s.index))?;
        }
    }
    Ok(())
}

/// Occupe toute la carte, comme un jeu sans limite d'images par seconde : des « images » d'environ 8 ms, 3 d'avance.
fn charge(secondes: f64) -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::*;
    let carte = Carte::new(None)?;
    unsafe { _ = windows::core::Interface::cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>(&carte.dev)?.SetGPUThreadPriority(0) };
    let p = Peintre::new(&carte)?;
    let t = Toile::new(&carte, 3840, 2160, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let mut fini = vec![];
    for _ in 0..3 {
        let mut q = None;
        unsafe { carte.dev.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q))? };
        fini.push(q.context("requête")?);
    }
    let attend = |q: &ID3D11Query| unsafe {
        let mut b = 0i32;
        while carte.ctx.GetData(q, Some(&mut b as *mut _ as _), 4, 0).is_err() || b == 0 {
            std::thread::sleep(Duration::from_micros(200));
        }
    };
    let fin = maintenant() + (secondes * 1e6) as u64;
    let (mut n, mut lot, mut debut) = (0usize, 4, maintenant());
    while maintenant() < fin {
        if n >= 3 {
            attend(&fini[n % 3]);
        }
        for k in 0..lot {
            p.mire(&t, (n * lot + k) as u32)?;
        }
        unsafe {
            carte.ctx.End(&fini[n % 3]);
            carte.ctx.Flush();
        }
        n += 1;
        if n % 20 == 0 {
            let par_image = (maintenant() - debut) / 20;
            lot = (lot as u64 * 8000 / par_image.max(1)).clamp(1, 400) as usize;
            debut = maintenant();
        }
    }
    println!("  (charge : {:.0} images/s de {lot} dessins)", n as f64 / secondes);
    Ok(())
}

/// Ce que le programme occupe : objets Windows, mémoire, mémoire de la carte (Mo).
fn poids() -> (u32, f64, f64) {
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::{ProcessStatus::*, Threading::*};
    use windows::core::Interface;
    unsafe {
        let (mut n, mut m) = (0, PROCESS_MEMORY_COUNTERS_EX::default());
        _ = GetProcessHandleCount(GetCurrentProcess(), &mut n);
        _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as _, size_of_val(&m) as u32);
        let mut v = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        if let Ok(Some(s)) = trouve("")
            && let Ok(a) = s.carte.cast::<IDXGIAdapter3>()
        {
            _ = a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut v);
        }
        (n, m.PrivateUsage as f64 / 1e6, v.CurrentUsage as f64 / 1e6)
    }
}

fn verifie(nom: &str, d: &[u8], ext: &str) -> Result<()> {
    let f = std::env::temp_dir().join(format!("canape-verif-{}.{ext}", std::process::id()));
    std::fs::write(&f, d)?;
    let s = Command::new("ffmpeg").args(["-v", "error", "-err_detect", "explode", "-i"]).arg(&f).args(["-f", "null", "-"]).output()?;
    let n = Command::new("ffprobe").args(["-v", "error", "-count_frames", "-show_entries", "stream=nb_read_frames,profile,level,color_range,color_space,color_primaries,color_transfer,has_b_frames", "-of", "csv=p=0"]).arg(&f).output()?;
    _ = std::fs::remove_file(&f);
    let e = String::from_utf8_lossy(&s.stderr);
    println!("  ffmpeg relit {nom} : {} | {}", if e.is_empty() { "aucune erreur" } else { e.lines().next().unwrap_or("") }, String::from_utf8_lossy(&n.stdout).trim());
    Ok(())
}

const EXT: [&str; 4] = ["", "h264", "hevc", "obu"];

fn vie(moteur: Moteur) -> Result<()> {
    println!("codecs de la carte : {:?}", codecs());
    for e in ecrans()? {
        println!("{} : {}x{} en {},{} principal {}", e.nom, e.w, e.h, e.x, e.y, e.principal);
    }
    let t: Partage = Default::default();
    t.lock().unwrap().garde = true;
    let (t2, t0) = (t.clone(), maintenant());
    let c = Capture::demarre_avec(Source::Mire { w: 2560, h: 1440 }, 60, moteur, move |e| note(&t2, e))?;
    println!("démarrage : {} ms", (maintenant() - t0) / 1000);
    let r = |l: &str| liste(l).unwrap_or_default();
    // une étape : applique, laisse une demi-seconde se poser, compte pendant `ms`
    let etape = |quoi: &str, l: &str, ms: u64| {
        if !l.is_empty() {
            c.flux(&r(l));
        }
        std::thread::sleep(Duration::from_millis(600));
        let avant: BTreeMap<_, _> = t.lock().unwrap().par_cle.iter().map(|(k, s)| (*k, (s.pts.len(), s.cles.len()))).collect();
        std::thread::sleep(Duration::from_millis(ms));
        println!("{quoi}");
        for (k, s) in &t.lock().unwrap().par_cle {
            let (i, cles) = avant.get(k).copied().unwrap_or((0, 0));
            let (p, o) = (&s.pts[i..], &s.tailles[i..]);
            if p.len() < 2 {
                println!("  {}p {} : arrêté", k.0, nom(k.1));
                continue;
            }
            let d = (p[p.len() - 1] - p[0]) as f64 / 1e6;
            let trou = p.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
            println!("  {}p {} : {:.1} images/s, {:.2} Mb/s, écart max {:.1} ms, {} clés, flux {:?}, trous {}", k.0, nom(k.1), (p.len() - 1) as f64 / d, o[1..].iter().sum::<usize>() as f64 * 8.0 / d / 1e6, trou as f64 / 1e3, s.cles.len() - cles, s.flux, s.trous);
        }
    };
    etape("un flux à 20 Mb/s", "h264:1440:20000000", 2500);
    etape("débit 6 Mb/s à chaud", "h264:1440:6000000", 2500);
    etape("débit 30 Mb/s à chaud", "h264:1440:30000000", 2500);
    etape("ajout de hevc 1080p et av1 720p", "h264:1440:20000000,hevc:1080:12000000,av1:720:5000000", 2500);
    etape("débit de hevc et av1 divisé par deux à chaud", "h264:1440:20000000,hevc:1080:6000000,av1:720:2500000", 2500);
    c.fps(30);
    etape("cadence 30", "", 2500);
    c.fps(60);
    etape("cadence 60", "", 2500);
    etape("av1 720p remplacé par du h264 540p, une image sur deux", "h264:1440:20000000,hevc:1080:12000000,h264:540:1500000:demi", 2500);
    etape("retour de av1 720p", "h264:1440:20000000,hevc:1080:6000000,av1:720:2500000", 1500);
    let (h, a) = (r("hevc:1080:1")[0].cle, r("av1:720:1")[0].cle);
    std::thread::scope(|s| {
        s.spawn(|| (0..200).for_each(|_| {
            c.image_cle(h);
            c.image_cle(a);
            std::thread::sleep(Duration::from_millis(12));
        }));
        etape("image clé demandée 80 fois par seconde en hevc et av1", "", 1500);
    });
    etape("retrait du 1440p", "hevc:1080:12000000,av1:720:5000000", 1500);
    c.panne();
    etape("carte « plantée » : tout est refait", "", 2000);
    let t0 = maintenant();
    drop(c);
    println!("arrêt : {} ms", (maintenant() - t0) / 1000);
    let n: usize = t.lock().unwrap().par_cle.values().map(|s| s.pts.len()).sum();
    std::thread::sleep(Duration::from_millis(300));
    println!("images après l'arrêt : {}", t.lock().unwrap().par_cle.values().map(|s| s.pts.len()).sum::<usize>() - n);
    for ((h, c, _), s) in &t.lock().unwrap().par_cle {
        verifie(&format!("{h}p {} ({} images, {} flux à la suite)", nom(*c), s.pts.len(), s.flux.len()), &s.data, EXT[*c as usize])?;
    }

    // Windows coupe la copie d'écran à chaque changement de résolution ou plein écran : combien de temps pour revenir ?
    {
        let s = trouve("")?.context("pas d'écran")?;
        let carte = Carte::new(Some(&s.carte))?;
        let (p, mut d) = (Peintre::new(&carte)?, Duplication::new(&carte, &s)?);
        let _anime = point::Point::new();
        let mut revient = || -> Result<u64> {
            let t = maintenant();
            while maintenant() < t + 3_000_000 {
                if let Prise::Neuve(_) = d.prend(&p)? {
                    d.coupe();
                    return Ok((maintenant() - t) / 1000);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            bail!("la copie d'écran ne revient pas")
        };
        println!("copie d'écran coupée puis rebranchée, 5 fois (ms) : {:?}", (0..6).map(|_| revient()).collect::<Result<Vec<_>>>()?.split_off(1));
    }

    println!("20 démarrages d'affilée, 3 flux à chaque fois");
    let tour = |k: u32| -> Result<(u64, u64)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let t0 = maintenant();
        let source = if k % 4 == 3 { Source::Ecran(String::new()) } else { Source::Mire { w: 2560, h: 1440 } };
        let c = Capture::demarre_avec(source, 60, moteur, move |e| {
            if let Evenement::Image(i) = e {
                _ = tx.lock().unwrap().send(i.cle);
            }
        })?;
        c.flux(&r("h264:1440:20000000,hevc:1080:12000000,av1:720:5000000"));
        let mut vus = std::collections::HashSet::new();
        while vus.len() < 3 {
            vus.insert(rx.recv_timeout(Duration::from_secs(5)).context("rien ne sort")?);
        }
        let premier = maintenant() - t0;
        std::thread::sleep(Duration::from_millis(150));
        let t0 = maintenant();
        drop(c);
        Ok((premier / 1000, (maintenant() - t0) / 1000))
    };
    for _ in 0..2 {
        tour(0)?;
        tour(3)?;
    }
    std::thread::sleep(Duration::from_millis(300));
    let avant = poids();
    let l = (0..20).map(tour).collect::<Result<Vec<_>>>()?;
    std::thread::sleep(Duration::from_millis(300));
    println!("  première image des 3 flux (ms) : {:?}", l.iter().map(|x| x.0).collect::<Vec<_>>());
    println!("  arrêt (ms) : {:?}", l.iter().map(|x| x.1).collect::<Vec<_>>());
    println!("  objets Windows, Mo, Mo sur la carte : avant {avant:.1?}, après {:.1?}", poids());
    Ok(())
}

/// Quand quelqu'un arrive avec une autre qualité, est-ce que l'image des autres saute ?
fn arrivees(moteur: Moteur) -> Result<()> {
    let t: Partage = Default::default();
    let t2 = t.clone();
    let c = Capture::demarre_avec(Source::Mire { w: 2560, h: 1440 }, 60, moteur, move |e| note(&t2, e))?;
    let base = "h264:1440:20000000";
    c.flux(&liste(base)?);
    std::thread::sleep(Duration::from_millis(1000));
    let essai = |quoi: &str, l: String| -> Result<()> {
        let k = (1440, 1, false);
        let n = t.lock().unwrap().par_cle.get(&k).map_or(0, |s| s.pts.len());
        let t0 = maintenant();
        c.flux(&liste(&l)?);
        std::thread::sleep(Duration::from_millis(1200));
        let g = t.lock().unwrap();
        let s = g.par_cle.get(&k).context("plus de 1440p")?;
        let sorties: Vec<u64> = s.pris[n - 1..].iter().zip(&s.lat[n - 1..]).map(|(p, l)| p + *l as u64).collect();
        let premiers: Vec<String> = g.par_cle.iter().filter(|(x, _)| **x != k)
            .filter_map(|(x, s)| s.pris.iter().zip(&s.lat).map(|(p, l)| p + *l as u64).find(|p| *p > t0).map(|p| format!("{} {}p {} ms", nom(x.1), x.0, (p - t0) / 1000))).collect();
        println!("  {quoi:<22} 1440p des autres : écart max entre deux images reçues {:.1} ms ; première image : {}", sorties.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0) as f64 / 1e3, premiers.join(", "));
        Ok(())
    };
    essai("rien ne change", base.into())?;
    for (quoi, l) in [("h264 720p arrive", "h264:720:5000000"), ("hevc 1080p arrive", "hevc:1080:9000000"), ("av1 1080p arrive", "av1:1080:9000000"), ("deux à la fois", "av1:720:5000000,hevc:540:1500000")] {
        essai(quoi, format!("{base},{l}"))?;
        essai("  et repart", base.into())?;
    }
    Ok(())
}

/// Même mire, même débit : nous, Media Foundation et ffmpeg *_nvenc (preset p4, tune ull).
fn qualite(dossier: &str, court: bool) -> Result<()> {
    std::fs::create_dir_all(dossier)?;
    const N: u32 = 240;
    let carte = Carte::new(None)?;
    let p = Peintre::new(&carte)?;
    let mire = Toile::new(&carte, 2560, 1440, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM)?;
    let essais: [(u32, u32, &[u32]); 2] = if court { [(1920, 1080, &[6_500_000, 9_000_000, 13_000_000, 18_000_000, 26_000_000]), (2560, 1440, &[15_000_000, 22_000_000, 32_000_000])] }
        else { [(1920, 1080, &[8_000_000, 12_000_000]), (2560, 1440, &[15_000_000, 20_000_000])] };
    for (w, h, debits) in essais {
        let images = (0..4).map(|_| Nv12::new(&carte, w, h)).collect::<Result<Vec<_>>>()?;
        let red = Reduction::new(&carte, (2560, 1440), (w, h))?;
        let brut = format!("{dossier}/brut_{h}.nv12");
        let mut f = std::io::BufWriter::new(std::fs::File::create(&brut)?);
        for n in 0..N {
            p.mire(&mire, n)?;
            p.nv12(&red, &mire, &images[0]);
            f.write_all(&relit_nv12(&carte, &images[0])?)?;
        }
        drop(f);
        let taille = format!("{w}x{h}");
        let note = |quoi: &str, fichier: &str| -> Result<()> {
            let filtre = "[0:v]setpts=N/60/TB,format=yuv420p,split=3[a][b][c];[1:v]setpts=N/60/TB,format=yuv420p,split=3[d][e][f];[a][d]psnr;[b][e]ssim;[c][f]libvmaf=n_threads=16";
            let s = Command::new("ffmpeg").args(["-hide_banner", "-r", "60", "-i", fichier, "-r", "60", "-f", "rawvideo", "-pix_fmt", "nv12", "-s", &taille, "-i", &brut, "-lavfi", filtre, "-f", "null", "-"]).output()?;
            let e = String::from_utf8_lossy(&s.stderr).into_owned();
            let v = |cle: &str| e.split(cle).nth(1).and_then(|x| x.split_whitespace().next()).unwrap_or("?").to_string();
            let mbps = std::fs::metadata(fichier)?.len() as f64 * 8.0 * 60.0 / N as f64 / 1e6;
            println!("  {quoi:<28} PSNR-Y {:.6} SSIM {:.8} VMAF {:.6}  {mbps:.2} Mb/s", v("PSNR y:"), v("SSIM Y:"), v("VMAF score: "));
            Ok(())
        };
        for &debit in debits {
            for c in [Codec::H264, Codec::Hevc, Codec::Av1] {
                println!("{taille}p60 {c:?} à {} Mb/s", debit / 1_000_000);
                for m in [Moteur::Nvenc, Moteur::MediaFoundation].into_iter().take(if court { 1 } else { 2 }) {
                    let mut e = match ouvre(&carte, &images, Demande { codec: c, w, h, fps: 60, debit }, m, None) {
                        Ok(e) => e,
                        Err(e) => {
                            println!("  {m:?} : {e:#}");
                            continue;
                        }
                    };
                    let mut d = vec![];
                    for n in 0..N {
                        p.mire(&mire, n)?;
                        p.nv12(&red, &mire, &images[n as usize % 4]);
                        e.encode(n as usize % 4, n as u64 * 16_667, n == 0, &mut |b| d.extend_from_slice(&b.data))?;
                    }
                    let f = format!("{dossier}/essai.{}", EXT[c as usize]);
                    std::fs::write(&f, d)?;
                    note(e.nom(), &f)?;
                }
                if court { continue }
                let f = format!("{dossier}/ffmpeg.{}", EXT[c as usize]);
                for (quoi, tampon) in [("ffmpeg p4 ull, même tampon", Some(debit / 30)), ("ffmpeg p4 ull, tampon 2 s", None)] {
                    let mut x = Command::new("ffmpeg");
                    x.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "nv12", "-color_range", "tv", "-colorspace", "bt709", "-s", &taille, "-r", "60", "-i", &brut]);
                    x.args(["-c:v", &format!("{}_nvenc", nom(c as u8)), "-preset", "p4", "-tune", "ull", "-rc", "cbr", "-bf", "0", "-g", "9999", "-zerolatency", "1", "-b:v", &debit.to_string()]);
                    if let Some(t) = tampon {
                        x.args(["-bufsize", &t.to_string()]);
                    }
                    if !x.arg(&f).status()?.success() {
                        bail!("ffmpeg a échoué");
                    }
                    note(quoi, &f)?;
                }
            }
        }
    }
    std::fs::remove_dir_all(dossier)?;
    Ok(())
}

/// H264 en plusieurs tranches : ce que ça coûte à l'image, et ce que ça rapporte à un PC qui décode sans puce vidéo.
fn tranches(dossier: &str) -> Result<()> {
    std::fs::create_dir_all(dossier)?;
    const N: u32 = 300;
    let carte = Carte::new(None)?;
    let p = Peintre::new(&carte)?;
    let mire = Toile::new(&carte, 2560, 1440, windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM)?;
    for (w, h, debit) in [(1280, 720, 6_500_000), (1920, 1080, 13_000_000)] {
        let images = (0..4).map(|_| Nv12::new(&carte, w, h)).collect::<Result<Vec<_>>>()?;
        let red = Reduction::new(&carte, (2560, 1440), (w, h))?;
        let mut brut = std::io::BufWriter::new(std::fs::File::create(format!("{dossier}/{h}.nv12"))?);
        for (i, (t, lissage, entropie)) in [(1, 0, 0), (4, 0, 0), (4, 2, 0), (4, 2, 2)].into_iter().enumerate() {
            let fin = Finesse { tranches: t, lissage, entropie, ..Finesse::pour(Codec::H264) };
            let mut e = ouvre(&carte, &images, Demande { codec: Codec::H264, w, h, fps: 60, debit }, Moteur::Nvenc, Some(fin))?;
            let mut d = vec![];
            for n in 0..N {
                p.mire(&mire, n)?;
                p.nv12(&red, &mire, &images[n as usize % 4]);
                if t == 1 { brut.write_all(&relit_nv12(&carte, &images[n as usize % 4])?)? }
                e.encode(n as usize % 4, n as u64 * 16_667, n == 0, &mut |b| d.extend_from_slice(&b.data))?;
            }
            std::fs::write(format!("{dossier}/{h}_{i}.h264"), d)?;
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let m = if a.iter().any(|x| x == "--mf") { Moteur::MediaFoundation } else { Moteur::Auto };
    match a.first().map(String::as_str) {
        Some("direct") if a.len() >= 4 => direct(&a[1..]),
        Some("vie") => vie(m),
        Some("arrivees") => arrivees(m),
        Some("qualite") if a.len() == 2 => qualite(&a[1], false),
        Some("debits") if a.len() == 2 => qualite(&a[1], true),
        Some("tranches") if a.len() == 2 => tranches(&a[1]),
        Some("charge") if a.len() == 2 => charge(a[1].parse()?),
        _ => bail!("voir le haut de examples/mesure/main.rs"),
    }
}
