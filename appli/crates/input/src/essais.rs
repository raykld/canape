//! Les essais sur le vrai Windows. Ceux marqués `ignore` branchent des manettes ou touchent au clavier et à la souris :
//! cargo test -p canape-input -- --ignored --nocapture --test-threads=1
use crate::*;
use serde_json::json;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::Instant;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::XboxController::*;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
use windows::core::w;

const MS: Duration = Duration::from_millis(1);

fn lis(i: u32) -> Option<XINPUT_GAMEPAD> {
    let mut s = XINPUT_STATE::default();
    (unsafe { XInputGetState(i, &mut s) } == 0).then_some(s.Gamepad)
}
/// Les places prises avant l'essai (en laissant partir les manettes de l'essai d'avant).
fn deja() -> Vec<u32> {
    sleep(MS * 500);
    places()
}
fn places() -> Vec<u32> {
    (0..4).filter(|i| lis(*i).is_some()).collect()
}
/// Les manettes Xbox 360 que Windows croit branchées, vraies ou virtuelles.
fn presentes() -> usize {
    branchees(w!("USB\\VID_045E&PID_028E"))
}
fn branchees(quoi: windows::core::PCWSTR) -> usize {
    let f = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut n = 0;
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, quoi, f) != CR_SUCCESS || n < 2 {
            return 0;
        }
        let mut v = vec![0u16; n as usize];
        CM_Get_Device_ID_ListW(quoi, &mut v, f);
        v.split(|c| *c == 0).filter(|c| !c.is_empty()).count()
    }
}
/// Attend jusqu'à ce que ce soit vrai ; rend le temps passé.
fn attends(max: Duration, f: impl Fn() -> bool) -> Option<Duration> {
    let t = Instant::now();
    while !f() {
        if t.elapsed() > max {
            return None;
        }
        sleep(MS);
    }
    Some(t.elapsed())
}
fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e4).round() / 10.
}

/// La table des touches, vérifiée par Windows lui-même sans rien taper.
#[test]
fn scancodes() {
    let vk = |code: &str| {
        let s = clavier::scancode(code).unwrap_or_else(|| panic!("{code} manque"));
        VIRTUAL_KEY(unsafe { MapVirtualKeyW(s as u32, MAPVK_VSC_TO_VK_EX) } as u16)
    };
    // les touches qui ne dépendent pas de la langue du clavier
    for (code, attendu) in [
        ("Escape", VK_ESCAPE), ("Backspace", VK_BACK), ("Tab", VK_TAB), ("Enter", VK_RETURN), ("Space", VK_SPACE),
        ("ControlLeft", VK_LCONTROL), ("ControlRight", VK_RCONTROL), ("ShiftLeft", VK_LSHIFT), ("ShiftRight", VK_RSHIFT),
        ("AltLeft", VK_LMENU), ("AltRight", VK_RMENU), ("CapsLock", VK_CAPITAL), ("NumLock", VK_NUMLOCK), ("ScrollLock", VK_SCROLL),
        ("Home", VK_HOME), ("End", VK_END), ("PageUp", VK_PRIOR), ("PageDown", VK_NEXT), ("Insert", VK_INSERT), ("Delete", VK_DELETE),
        ("ArrowUp", VK_UP), ("ArrowDown", VK_DOWN), ("ArrowLeft", VK_LEFT), ("ArrowRight", VK_RIGHT), ("PrintScreen", VK_SNAPSHOT),
        ("MetaLeft", VK_LWIN), ("MetaRight", VK_RWIN), ("ContextMenu", VK_APPS), ("Pause", VK_PAUSE),
        ("NumpadMultiply", VK_MULTIPLY), ("NumpadDivide", VK_DIVIDE), ("NumpadAdd", VK_ADD), ("NumpadSubtract", VK_SUBTRACT),
        ("F1", VK_F1), ("F5", VK_F5), ("F10", VK_F10), ("F11", VK_F11), ("F12", VK_F12),
    ] {
        assert_eq!(vk(code), attendu, "{code}");
    }
    for code in ["Digit0", "Digit1", "KeyA", "KeyZ", "KeyP", "KeyL", "KeyM", "NumpadEnter", "Numpad0", "NumpadDecimal", "IntlBackslash", "Backquote"] {
        assert_ne!(vk(code).0, 0, "{code}");
    }
    assert_eq!(clavier::scancode("KeyA"), Some(0x1E));
    assert_eq!(clavier::scancode("KeyM"), Some(0x32));
    assert_eq!(clavier::scancode("Digit0"), Some(0x0B));
    for faux in ["", "Key", "KeyAA", "Keyé", "Digit10", "a", "F13", "Digit"] {
        assert_eq!(clavier::scancode(faux), None, "{faux}");
    }
}

/// Tout ce qui est tordu est ignoré, sans jamais planter ni brancher une manette.
#[test]
fn malformes() {
    let mut c = Commandes::new();
    c.zone(Zone { x: i32::MIN, y: i32::MAX, w: 0, h: -5 });
    let enorme: Value = serde_json::from_str(r#"{"t":"m","x":1e308,"y":-1e308}"#).unwrap();
    for e in [
        json!(null), json!(3), json!("g"), json!([]), json!({}), json!({"t": 5}), json!({"t": null}), json!({"t": "zzz"}), enorme,
        json!({"t": "g"}), json!({"t": "g", "b": "1"}), json!({"t": "g", "b": null, "l": 3, "a": {}}), json!({"t": "g", "b": [1]}),
        json!({"t": "k", "c": "KeyA", "d": 1}), json!({"t": "b", "b": 0, "d": 1}), json!({"t": "m", "x": 0.5, "y": 0.5}),
        json!({"t": "r", "x": 5, "y": 5}), json!({"t": "w", "y": 120}), json!({"t": "gx"}), json!({"t": "up"}),
    ] {
        c.traite(&e);
    }
    assert!(c.touches.is_empty() && c.boutons.is_empty());
}

fn etat(b: u32, l: [f64; 2], a: [f64; 4]) -> Value {
    json!({"t": "g", "b": b, "l": l, "a": a})
}

#[test]
#[ignore]
fn quatre_manettes() {
    let avant = deja();
    println!("places déjà prises : {avant:?}, driver : {:?}", manettes());
    let libres = 4 - avant.len();
    let t = Instant::now();
    let mut c: Vec<_> = (0..libres).map(|_| Commandes::new()).collect();
    // à chacun son état, pour savoir qui est qui
    for (i, c) in c.iter_mut().enumerate() {
        c.traite(&etat(1 << i | 1 << 12, [0.5, 1.], [(i + 1) as f64 / 10., -0.5, 0., 1.]));
    }
    println!("traite : {:.3} ms pour tout le monde", t.elapsed().as_secs_f64() * 1e3);
    let qui = |i: usize| (0..4).filter(|p| !avant.contains(p)).find(|p| lis(*p).is_some_and(|g| g.wButtons.0 == [0x1001, 0x2001, 0x4001, 0x8001][i]));
    for i in 0..libres {
        attends(MS * 20_000, || qui(i).is_some()).unwrap_or_else(|| panic!("manette {i} absente"));
        let g = lis(qui(i).unwrap()).unwrap();
        println!("manette {i} -> place {:?} après {} ms : {:#x} {} {} {} {} {} {}", qui(i).unwrap(), ms(t.elapsed()), g.wButtons.0,
            g.bLeftTrigger, g.bRightTrigger, g.sThumbLX, g.sThumbLY, g.sThumbRX, g.sThumbRY);
        assert_eq!((g.bLeftTrigger, g.bRightTrigger), (128, 255));
        assert_eq!((g.sThumbLX, g.sThumbLY, g.sThumbRX, g.sThumbRY), (((i + 1) as f64 / 10. * 32767.).round() as i16, 16384, 0, -32767));
    }

    // une 5e attend son tour, et prend la place dès qu'elle se libère
    if avant.is_empty() {
        let mut cinq = Commandes::new();
        cinq.traite(&etat(1 << 9, [0.; 2], [0.; 4]));
        sleep(MS * 600);
        let start = |g: XINPUT_GAMEPAD| g.wButtons.0 == 0x10;
        assert!(!(0..4).any(|p| lis(p).is_some_and(start)));
        let t = Instant::now();
        c[1].traite(&json!({"t": "gx"}));
        attends(MS * 20_000, || (0..4).any(|p| lis(p).is_some_and(start))).expect("la 5e n'a pas pris la place");
        println!("la 5e prend la place laissée en {} ms", ms(t.elapsed()));
    }
    // le jeu fait vibrer la première
    let recu = Arc::new(Mutex::new(Vec::new()));
    let r = recu.clone();
    c[0].vibrations(move |g, p| r.lock().unwrap().push((Instant::now(), g, p)));
    let place = qui(0).unwrap();
    for (g, p) in [(65535, 0), (0, 32768), (0, 0)] {
        let t = Instant::now();
        assert_eq!(unsafe { XInputSetState(place, &XINPUT_VIBRATION { wLeftMotorSpeed: g, wRightMotorSpeed: p }) }, 0);
        let d = attends(MS * 1000, || recu.lock().unwrap().last().is_some_and(|v| (v.1, v.2) == ((g >> 8) as u8, (p >> 8) as u8)));
        println!("vibration {g} {p} reçue en {:?} ms", d.map(|_| ms(recu.lock().unwrap().last().unwrap().0 - t)));
        assert!(d.is_some());
    }
    // états tordus sur une manette branchée
    for e in [r#"{"t":"g","b":1e300,"l":[1e300,-1e300],"a":[1e300,-1e300,null,"x"]}"#, r#"{"t":"g","b":0,"l":"x","a":7}"#, r#"{"t":"g","b":-4,"l":[],"a":[]}"#] {
        c[0].traite(&serde_json::from_str(e).unwrap());
        sleep(MS * 60);
        let g = lis(place).unwrap();
        println!("{e} -> {:#x} {} {} {} {}", g.wButtons.0, g.bLeftTrigger, g.bRightTrigger, g.sThumbLX, g.sThumbLY);
        assert_eq!(g.wButtons.0, 0);
    }
    drop(c);
    let d = attends(MS * 5000, || places() == avant).expect("fantôme !");
    println!("toutes débranchées en {} ms", ms(d));
}

#[test]
#[ignore]
fn appuis_brefs() {
    let avant = deja();
    let mut c = Commandes::new();
    c.traite(&etat(1 << 5, [0.; 2], [0.; 4])); // RB, pour la reconnaître
    let qui = || (0..4).filter(|p| !avant.contains(p)).find(|p| lis(*p).is_some_and(|g| g.wButtons.0 == 0x200));
    attends(MS * 20_000, || qui().is_some()).expect("absente");
    let p = qui().unwrap();
    for (images, colles) in [(60, 1), (30, 1), (30, 2), (60, 3)] {
        let pas = Duration::from_micros(1_000_000 / images);
        let (mut vus, mut bas, mut gvus, mut gbas, mut retard) = (0, false, 0, false, Duration::ZERO);
        const N: u32 = 20;
        for i in 0..N / colles {
            let t = Instant::now();
            for _ in 0..colles {
                c.traite(&etat(1 << 5 | 1, [1., 0.], [0.; 4])); // A et LT appuyés...
                c.traite(&etat(1 << 5, [0.; 2], [0.; 4])); // ... et relâchés la même microseconde
            }
            let fin = t + Duration::from_millis(100 * colles as u64 + 40 + i as u64 % 7);
            while Instant::now() < fin {
                let g = lis(p).unwrap();
                let (b, l) = (g.wButtons.0 & 0x1000 != 0, g.bLeftTrigger > 30);
                if b && !bas {
                    vus += 1;
                    retard = retard.max(if colles == 1 { t.elapsed() } else { Duration::ZERO });
                }
                gvus += (l && !gbas) as u32;
                (bas, gbas) = (b, l);
                sleep(pas);
            }
            assert!(!bas && !gbas);
        }
        println!("jeu à {images} images/s, {colles} appui(s) collé(s) : {vus}/{} vus, gâchette {gvus}, retard max {} ms", N / colles * colles, ms(retard));
        assert_eq!((vus, gvus), (N / colles * colles, N / colles * colles));
    }
    // temps entre traite() et ce que lit le jeu
    let mut d: Vec<_> = (0..200).map(|i| {
        let x = (i % 100 + 1) as f64 / 200.;
        let t = Instant::now();
        c.traite(&etat(1 << 5, [0.; 2], [x, 0., 0., 0.]));
        while lis(p).unwrap().sThumbLX != (x * 32767.).round() as i16 {
            assert!(t.elapsed() < MS * 1000, "état perdu");
            std::hint::spin_loop();
        }
        let d = t.elapsed();
        sleep(MS * 3);
        d
    }).collect();
    d.sort();
    println!("de traite() à XInput : médiane {:.3} ms, max {:.3} ms", d[100].as_secs_f64() * 1e3, d[199].as_secs_f64() * 1e3);
}

#[test]
#[ignore]
fn vingt_branchements() {
    let (avant, pres) = (deja(), presentes());
    let mut temps = Vec::new();
    for i in 0..20u32 {
        let t = Instant::now();
        let mut c = Commandes::new();
        c.traite(&etat(1 << 9, [0.; 2], [0.; 4]));
        match i % 4 {
            0 => {} // débranchée avant même d'exister : c'est ce qui faisait les fantômes
            1 => sleep(MS * (i / 4)), // en plein branchement
            _ => {
                let la = || (0..4).any(|p| !avant.contains(&p) && lis(p).is_some_and(|g| g.wButtons.0 == 0x10));
                attends(MS * 20_000, la).unwrap_or_else(|| panic!("tour {i} : jamais vue"));
                temps.push(ms(t.elapsed()));
                if i % 4 == 3 {
                    // débranchée, rebranchée aussitôt, sur la même Commandes
                    c.traite(&json!({"t": "gx"}));
                    sleep(MS * 150);
                    assert_eq!(places(), avant, "tour {i} : gx ignoré");
                    c.traite(&etat(1 << 9, [0.; 2], [0.; 4]));
                    attends(MS * 20_000, la).unwrap_or_else(|| panic!("tour {i} : jamais revenue"));
                }
            }
        }
        let t = Instant::now();
        drop(c);
        assert!(t.elapsed() < MS * 20, "Drop bloque : {:?}", t.elapsed());
    }
    println!("prête en (ms) : {temps:?}");
    sleep(MS * 3000); // laisse sortir les retardataires
    println!("places XInput {avant:?} -> {:?}, manettes vues par Windows {pres} -> {}", places(), presentes());
    assert_eq!((places(), presentes()), (avant, pres), "fantôme !");
}

#[test]
#[ignore]
fn clavier_et_souris() {
    let tenue = || unsafe { GetAsyncKeyState(VK_RSHIFT.0 as i32) } < 0;
    assert!(!tenue(), "quelqu'un tient Maj droite");
    let touche = |d: Value| json!({"t": "k", "c": "ShiftRight", "d": d});
    let mut c = Commandes::new();
    c.traite(&touche(json!(1)));
    sleep(MS * 30);
    assert!(!tenue(), "clavier bloqué, mais la touche passe");
    c.clavier(true);
    let t = Instant::now();
    c.traite(&touche(json!(1)));
    let appel = t.elapsed();
    let vue = attends(MS * 500, tenue);
    c.traite(&touche(json!(0)));
    let relachee = attends(MS * 500, || !tenue());
    println!("traite {:.3} ms, touche vue en {vue:?}, relâchée en {relachee:?}", appel.as_secs_f64() * 1e3);
    assert!(vue.is_some() && relachee.is_some());
    // couper le clavier la relâche, jeter les commandes aussi
    c.traite(&touche(json!(true)));
    assert!(attends(MS * 500, tenue).is_some());
    c.clavier(false);
    assert!(attends(MS * 500, || !tenue()).is_some(), "clavier(false) ne relâche pas");
    c.clavier(true);
    c.traite(&touche(json!(1)));
    drop(c);
    assert!(!tenue(), "Drop ne relâche pas");

    // la souris : quelques pixels précis, et retour immédiat
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let ou = || {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.unwrap();
        (p.x, p.y)
    };
    let depart = ou();
    let mut c = Commandes::new();
    let ecran = Zone { x: 0, y: 0, w: 2560, h: 1440 };
    c.zone(ecran);
    c.clavier(true);
    let mut rates = Vec::new();
    let vise = [(1280, 720), (1281, 721), (853, 479), (1706, 961), (1000, 333)];
    for (x, y) in vise {
        c.traite(&json!({"t": "m", "x": x as f64 / ecran.w as f64, "y": y as f64 / ecran.h as f64}));
        clavier::attends_fini(MS * 200);
        if ou() != (x, y) {
            rates.push(((x, y), ou()));
        }
    }
    c.traite(&json!({"t": "m", "x": depart.0 as f64 / ecran.w as f64, "y": depart.1 as f64 / ecran.h as f64}));
    clavier::attends_fini(MS * 200);
    println!("souris : départ {depart:?}, arrivée {:?}, à côté : {rates:?}", ou());
    assert!(rates.is_empty());
    assert_eq!(ou(), depart);
}

/// Cinquante changements d'avis : rien ne plante et rien ne traîne.
#[test]
#[ignore = "branche de vraies manettes virtuelles"]
fn va_et_vient_ps4() {
    let compte = || (branchees(w!("USB\\VID_054C&PID_05C4&REV_0100")), presentes());
    let avant = compte();
    let mut m = [Commandes::new(), Commandes::new()];
    for i in 0..50 {
        crate::playstation(i % 2 == 0);
        m.iter_mut().for_each(|c| c.traite(&etat(i as u32, [0., 0.], [0.; 4])));
        sleep(MS * if i % 5 == 0 { 600 } else { 90 });
    }
    crate::playstation(false);
    drop(m);
    assert!(attends(Duration::from_secs(15), || compte() == avant).is_some(), "manette fantome : {:?}", compte());
}

/// Deux manettes PS4, lues comme le ferait un vieux jeu (winmm), puis retour en Xbox.
#[test]
#[ignore = "branche de vraies manettes virtuelles"]
fn manettes_ps4() {
    use windows::Win32::Media::Multimedia::{JOYCAPSW, JOYINFOEX, joyGetDevCapsW, joyGetPosEx};
    let ps4 = || (0..16u32).filter(|i| {
        let mut c = JOYCAPSW::default();
        unsafe { joyGetDevCapsW(*i as usize, &mut c, size_of::<JOYCAPSW>() as u32) == 0 && (c.wMid, c.wPid) == (0x054C, 0x05C4) }
    }).filter_map(|i| {
        let mut j = JOYINFOEX { dwSize: size_of::<JOYINFOEX>() as u32, dwFlags: 0xFF, ..Default::default() };
        (unsafe { joyGetPosEx(i, &mut j) } == 0).then_some(j)
    }).collect::<Vec<_>>();
    struct Xbox;
    impl Drop for Xbox {
        fn drop(&mut self) {
            crate::playstation(false); // même si l'essai rate
        }
    }
    let _xbox = Xbox;
    // (lire par winmm pendant qu'on branche ou débranche fait planter winmm lui-même : on ne lit que quand rien ne bouge)
    let compte = || (branchees(w!("USB\\VID_054C&PID_05C4&REV_0100")), presentes());
    let avant = compte();
    crate::playstation(true);
    let mut m = [Commandes::new(), Commandes::new()];
    m.iter_mut().for_each(|c| c.traite(&etat(1 | 1 << 12 | 1 << 15, [1., 0.], [1., -1., 0., 0.])));
    let t = attends(Duration::from_secs(15), || compte().0 == avant.0 + 2);
    sleep(MS * 1000);
    println!("2 manettes PS4 vues par Windows en {t:?}");
    assert!(t.is_some());
    let bon = attends(Duration::from_secs(3), || ps4().iter().filter(|j| {
        let (b, x, y, croix) = (j.dwButtons, j.dwXpos, j.dwYpos, j.dwPOV);
        b == 2 | 1 << 6 && x > 65000 && y < 500 && croix == 4500 // croix + L2, stick en haut a droite, fleche haut-droite
    }).count() == 2);
    println!("etat lu : {:?}", ps4().iter().map(|j| { let j = *j; (j.dwButtons, j.dwXpos, j.dwYpos, j.dwPOV) }).collect::<Vec<_>>());
    assert!(bon.is_some());
    crate::playstation(false); // en pleine partie : elles se rebranchent en Xbox
    let t = attends(Duration::from_secs(15), || compte() == (avant.0, avant.1 + 2));
    println!("redevenues Xbox en {t:?}");
    assert!(t.is_some());
    drop(m);
    assert!(attends(Duration::from_secs(10), || compte() == avant).is_some(), "manette fantome");
}
