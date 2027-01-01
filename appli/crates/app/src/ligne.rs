//! Combien on peut envoyer a chaque pote. L'envoi de la box de l'hote est la vraie limite, et tous se la partagent :
//! on part au milieu, on monte tant que ca passe, on baisse des que ca coince. Appele une fois par seconde.
//! Un accroc (un trou de wifi) n'est pas une limite : on remonte vite, et on ne devient prudent que si ca recoince au meme debit.
use canape_net::Lien;
use canape_video::Codec;

/// Les crans de qualite : (hauteur, une image sur deux). Quand ca coince, on garde le 720p et on passe a 30 images/s :
/// c'est plus lisible que du 540p a 60. Le 540p, c'est quand il ne reste vraiment rien.
pub const CRANS: [(u32, bool); 5] = [(540, true), (720, true), (720, false), (1080, false), (1440, false)];
/// Le debit d'une image sur deux, par rapport a toutes.
pub const DEMI: f64 = 0.65;
const DEPART: f64 = 24e6; // a partager entre tous au debut
/// Un inconnu part la : deja du 1080p60, mais pas de quoi noyer une petite ligne. Ensuite ca monte vite tant que ca passe.
const INCONNU: f64 = 8e6;
const PLANCHER: f64 = 0.5e6;
const PATIENCE: u32 = 5;
const PRUDENCE: u32 = 40; // une vraie limite : on retente rarement

/// Quand la ligne est bonne, on donne plus que l'ideal : mesure a 1080p60, +3 points de VMAF pour moitie plus de debit.
/// A plus de deux, la box de l'hote est a tout le monde : on attend que tout soit tranquille, puis on monte marche par marche.
pub const AISANCE: f64 = 1.5;
pub const AISANCE_A: usize = 2;
const MARCHES: (u32, u32) = (20, 5); // la premiere apres 20 s sans aucun souci, puis une toutes les 5 s, de 10 %

const LARGE: f64 = 1e9; // meme reseau : pas de limite

/// Debit ideal en 60 images/s, en bit/s.
pub fn ideal(hauteur: u32, codec: Codec) -> f64 {
    let base = match hauteur {
        1440.. => 22e6,
        1080.. => 13e6,
        720.. => 6.5e6,
        _ => 3e6,
    };
    // mesure sur la RTX 5070 et chiffres de NVIDIA : AV1 fait aussi bien que H264 avec un tiers de moins, HEVC un quart
    base * match codec { Codec::H264 => 1.0, Codec::Hevc => 0.75, Codec::Av1 => 0.68 }
}

pub struct Ligne {
    /// bit/s autorises pour lui
    pub permis: f64,
    pub cran: usize,
    pub proche: bool,
    plafond: f64, // la ou ca a coince la derniere fois
    calme: u32,   // secondes sans souci
    attente: u32, // secondes avant de retenter au-dela du plafond
    preuves: u32, // combien de fois de suite ca a coince au meme debit : a partir d'une, c'est une vraie limite
    serie: u32,   // baisses d'affilee
    depuis: u32,  // secondes depuis la derniere baisse
    prete: f64,   // ce qu'il avait avant d'en laisser a un autre
    /// jamais plus que ca : la part que l'hote lui laisse (sauf sur le meme reseau)
    pub max: f64,
    repos: u32,   // apres une baisse, on laisse la file se vider avant de juger
    coince: bool, // sa ligne a coince a cette seconde
    don: u32,     // secondes depuis qu'un autre lui a laisse de la place
    pause: u32,   // secondes avant de pouvoir en redemander
    refus: u32,   // la prochaine pause : double si la place donnee ne lui sert a rien
    prouve: f64,  // le plus gros debit qui est deja passe sans souci
    hier: f64,    // celui de la seconde d'avant : un souci met un moment a se voir
    sage: u32,    // secondes d'affilee sans aucun souci
    aise: bool,   // rien n'a encore coince au-dela de l'ideal
    /// on lui envoie plus que l'ideal en ce moment
    pub ample: bool,
}

impl Ligne {
    /// `connu` : ce que sa connexion tenait la derniere fois. Une petite ligne part doucement au lieu de geler, une bonne part plus haut.
    pub fn new(n: usize, connu: Option<f64>) -> Self {
        let part = DEPART / n.max(1) as f64;
        let permis = connu.map_or(part.min(INCONNU), |c| (c * 0.85).clamp(PLANCHER, part * 1.5));
        Self { permis, cran: cran(permis, Codec::H264, 0), proche: false, plafond: LARGE, calme: 0, attente: PATIENCE, preuves: 0, serie: 0, depuis: u32::MAX, prete: 0.0, max: LARGE, repos: 0, coince: false, don: u32::MAX, pause: 15, refus: 30, prouve: 0.0, hier: 0.0, sage: 0, aise: true, ample: false }
    }

    /// Combien de fois le debit ideal on peut lui envoyer, quand ils sont `loin` a ne pas etre sur notre reseau.
    pub fn marge(&self, loin: usize) -> f64 {
        if self.proche {
            2.0
        } else if !self.aise || self.prouve <= 0.0 {
            1.0
        } else if loin <= AISANCE_A {
            AISANCE
        } else {
            (1.0 + self.marche() as f64 * 0.1).min(AISANCE)
        }
    }

    fn marche(&self) -> u32 {
        (self.sage + MARCHES.1).saturating_sub(MARCHES.0) / MARCHES.1
    }

    /// Ce que sa connexion tient, a retenir pour la prochaine fois. Sur le meme reseau, ca ne veut rien dire.
    pub fn tenu(&self) -> Option<f64> {
        (!self.proche && self.permis < LARGE).then(|| self.permis.min(if self.preuves > 0 { self.plafond * 0.85 } else { LARGE }))
    }

    /// Quelqu'un d'autre arrive : on lui laisse sa part.
    pub fn partage(&mut self, n: usize) {
        if !self.proche {
            self.permis = self.permis.min(DEPART / n.max(1) as f64);
        }
    }

    /// `envoi` : le debit demande a l'encodeur pour lui en ce moment. Vrai si le reglage a change.
    pub fn seconde(&mut self, l: &Lien, codec: Codec, envoi: f64) -> bool {
        let avant = (self.permis, self.cran, self.proche, self.marche().min(5));
        self.sage = if l.sature { 0 } else { self.sage.saturating_add(1) };
        self.repos = self.repos.saturating_sub(1);
        self.coince = l.sature;
        self.don = self.don.saturating_add(1);
        self.depuis = self.depuis.saturating_add(1);
        self.pause = self.pause.saturating_sub(1);
        if l.sature {
            self.calme = 0;
            self.hier = 0.0;
            self.aise &= !self.ample; // le petit plus etait de trop : on n'insiste pas
            if self.repos == 0 {
                // ce que la ligne a vraiment laisse passer, avec de la marge
                let base = self.permis.min(envoi.max(PLANCHER));
                let passe = (l.mbps as f64 * 1e6).clamp(base * 0.35, base);
                // deux baisses d'affilee, c'est le meme accroc ; trois, ou ca recoince au meme debit, c'est une vraie limite
                let suite = self.depuis < 15;
                self.serie = if suite { self.serie + 1 } else { 0 };
                if self.plafond < LARGE && (self.serie > 1 || !suite && base >= self.plafond * 0.75 && self.depuis < self.attente + 30) {
                    self.preuves += 1;
                    self.attente = (self.attente * 2).clamp(PRUDENCE, 240);
                } else if !suite {
                    self.preuves = 0;
                    self.attente = PATIENCE;
                }
                if !suite || self.preuves > 0 {
                    self.plafond = base;
                }
                // jamais rien eu de mieux que ce qui vient de passer : ce n'est pas un accroc, c'est sa ligne. Pas besoin de s'y cogner deux fois
                if self.prouve < passe * 1.1 && passe < base * 0.8 && self.plafond > passe {
                    self.plafond = passe;
                    self.preuves = self.preuves.max(1);
                    self.attente = self.attente.max(PRUDENCE);
                }
                self.depuis = 0;
                self.permis = (passe * 0.7).max(PLANCHER);
                self.proche = false;
                self.repos = 4;
            }
        } else {
            self.calme += 1;
            self.prouve = self.prouve.max(self.hier);
            self.hier = l.mbps as f64 * 1e6;
            self.proche = l.direct && l.rtt_ms < 8.0 && (self.plafond >= LARGE || self.calme > 60);
            // une image immobile n'envoie presque rien : elle ne prouve pas que la ligne tiendrait plus
            let sert = l.mbps as f64 * 1e6 > envoi * 0.5 && envoi > self.permis * 0.5;
            // loin sous le debit qui passait avant l'accroc : on y retourne vite
            let (neuf, patience) = match self.plafond {
                LARGE.. if self.depuis == u32::MAX && self.permis < DEPART * 0.55 => (self.permis * 1.35, 1),
                LARGE.. => (self.permis * 1.2, 3),
                // juste sous ce qui a coince, et plus pres encore si ce n'etait sans doute qu'un accroc
                p if self.permis < p * if self.preuves > 0 { 0.8 } else { 0.9 } => ((self.permis * 1.35).min(p * if self.preuves > 0 { 0.82 } else { 0.95 }), 2),
                _ => (self.permis * 1.2, self.attente),
            };
            if self.proche {
                self.permis = LARGE;
            } else if self.permis >= LARGE {
                self.permis = DEPART; // il n'est plus tout pres
            } else if sert && self.calme >= patience {
                if self.permis > self.plafond * 1.3 {
                    (self.plafond, self.attente, self.preuves) = (LARGE, PATIENCE, 0); // l'ancienne limite n'existe plus
                }
                self.permis = neuf;
                self.calme = 0;
            }
        }
        if !self.proche {
            self.permis = self.permis.min(self.max.max(PLANCHER));
        }
        self.cran = cran(self.permis, codec, self.cran);
        avant != (self.permis, self.cran, self.proche, self.marche().min(5))
    }
}

/// La box de l'hote est a tout le monde : quand quelqu'un est bloque plus bas que les autres, le plus servi lui laisse
/// de la place. Si ca ne lui sert a rien (c'est sa ligne a lui qui est faible), on la rend et on espace les essais.
/// `voulu` : le debit utile a chacun, en bit/s. Appele une fois par seconde, apres `seconde`. Vrai si ca a change.
pub fn equilibre(l: &mut [(&mut Ligne, f64)]) -> bool {
    let coinces = l.iter().filter(|(x, _)| x.coince).count();
    if let Some(i) = l.iter().position(|(x, _)| x.coince && x.don < 25).filter(|_| coinces == 1) {
        let x = &mut *l[i].0;
        x.don = u32::MAX;
        x.pause = x.refus;
        x.refus = (x.refus * 2).min(900);
        for (k, (y, _)) in l.iter_mut().enumerate() {
            if k != i {
                y.plafond = LARGE;
                y.attente = PATIENCE;
                y.preuves = 0;
                y.permis = y.permis.max(y.prete); // il retrouve ce qu'il avait
            }
        }
        return false;
    }
    // on ne touche a rien pendant que ca coince ou que ca se calme (sauf si quelqu'un n'a plus rien, plus bas)
    let agite = l.iter().any(|(x, _)| x.coince || x.repos > 0 || x.don < 6);
    let sert = |(x, voulu): &(&mut Ligne, f64)| x.permis.min(*voulu);
    let ordre = |a: &f64, b: &f64| a.total_cmp(b);
    // le moins servi parmi ceux qui ont deja coince, et le plus servi de tous
    let pauvre = (0..l.len()).filter(|&i| !l[i].0.proche && l[i].0.pause == 0 && l[i].0.preuves > 0 && l[i].0.plafond < LARGE && l[i].0.permis < l[i].1 * 0.8)
        .min_by(|&a, &b| ordre(&sert(&l[a]), &sert(&l[b])));
    let riche = (0..l.len()).filter(|&i| !l[i].0.proche).max_by(|&a, &b| ordre(&sert(&l[a]), &sert(&l[b])));
    let (Some(p), Some(r)) = (pauvre, riche) else { return false };
    let (bas, haut) = (sert(&l[p]), sert(&l[r]));
    let noye = l[p].0.coince && l[p].0.preuves > 1 && haut > bas * 3.0;
    if haut < bas * 1.3 || agite && !noye {
        return false;
    }
    let part = (haut - bas) * 0.4;
    l.iter_mut().for_each(|(x, _)| x.prete = 0.0);
    l[r].0.prete = l[r].0.permis;
    for (i, permis) in [(r, haut - part), (p, bas + part * 0.9)] {
        let x = &mut *l[i].0;
        x.permis = permis;
        x.plafond = permis;
        x.attente = PRUDENCE;
        x.calme = 0;
    }
    l[p].0.don = 0;
    l[p].0.pause = 10;
    true
}

/// Le plus haut cran encore joli avec ce debit : au moins 40 % de l'ideal, un peu plus pour remonter.
fn cran(permis: f64, codec: Codec, actuel: usize) -> usize {
    let voulu = |i: usize| ideal(CRANS[i].0, codec) * if CRANS[i].1 { DEMI } else { 1.0 };
    (1..CRANS.len()).rev().find(|&i| permis >= voulu(i) * if i > actuel { 0.48 } else { 0.4 }).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// n potes derriere la meme box, qui envoie `box_` bit/s ; chacun recoit `chez` au plus. Rend l'etat final,
    /// `chance` : les premiers a qui la box ne fait jamais perdre de paquets, ce sont les autres qui trinquent.
    /// la part de mauvaises secondes et le debit moyen de chacun, sur les 60 dernieres secondes.
    fn simule_de(mut l: Vec<Ligne>, box_: f64, chez: &[f64], secondes: usize, juste: bool, chance: usize) -> (Vec<Ligne>, f64, Vec<f64>) {
        let n = chez.len();
        let (mut file, mut souci, mut mauvaises, mut moyenne) = (vec![0.0; n], vec![0u32; n], 0, vec![0.0; n]);
        for t in 0..secondes {
            let envoi: Vec<f64> = l.iter_mut().map(|x| {
                let i = ideal(CRANS[x.cran].0, Codec::H264) * if CRANS[x.cran].1 { DEMI } else { 1.0 };
                let d = x.permis.min(i * x.marge(n));
                x.ample = d > i * 1.05;
                d
            }).collect();
            let part = (box_ / envoi.iter().sum::<f64>()).min(1.0);
            let servis: f64 = envoi[..chance].iter().sum();
            let reste = ((box_ - servis) / envoi[chance..].iter().sum::<f64>()).clamp(0.0, 1.0);
            for i in 0..n {
                let passe = (envoi[i] * if chance == 0 { part } else if i < chance { 1.0 } else { reste }).min(chez[i]);
                file[i] = (file[i] + envoi[i] - passe - if envoi[i] <= passe { (chez[i] - passe).min((box_ - envoi.iter().sum::<f64>()).max(0.0)).max(0.0) } else { 0.0 }).clamp(0.0, envoi[i] * 0.3);
                souci[i] = if file[i] > envoi[i] * 0.15 { 3 } else { souci[i].saturating_sub(1) };
                if t + 60 >= secondes {
                    mauvaises += (file[i] > envoi[i] * 0.15) as u32;
                    moyenne[i] += passe / 60.0;
                }
                l[i].seconde(&Lien { rtt_ms: 30.0, direct: true, mbps: (passe / 1e6) as f32, retard_ms: 0.0, sature: souci[i] > 0 }, Codec::H264, envoi[i]);
            }
            if juste {
                equilibre(&mut l.iter_mut().map(|x| (x, ideal(1080, Codec::H264))).collect::<Vec<_>>());
            }
        }
        (l, mauvaises as f64 / (60 * n) as f64, moyenne)
    }

    fn simule(box_: f64, chez: &[f64], secondes: usize) -> (Vec<Ligne>, f64) {
        let (l, mal, _) = simule_de((0..chez.len()).map(|_| Ligne::new(chez.len(), None)).collect(), box_, chez, secondes, true, 0);
        (l, mal)
    }

    /// Deux potes servis en premier, deux qui ont coince : ce qui s'est passe en vrai.
    fn inegal() -> Vec<Ligne> {
        [5.4e6, 5.4e6, 1.6e6, 1.6e6].into_iter().map(|p| Ligne { permis: p, cran: cran(p, Codec::H264, 3), plafond: p, preuves: 1, attente: 20, ..Ligne::new(4, None) }).collect()
    }

    #[test]
    fn les_parts_se_reequilibrent() {
        for chance in [0, 2] {
            let (_, mal0, avant) = simule_de(inegal(), 14e6, &[90e6; 4], 180, false, chance);
            let (l, mal, apres) = simule_de(inegal(), 14e6, &[90e6; 4], 180, true, chance);
            println!("chance {chance} avant {avant:.0?} mal {mal0:.2} | apres {apres:.0?} mal {mal:.2} crans {:?}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
            let ecart = apres.iter().cloned().fold(0.0, f64::max) / apres.iter().cloned().fold(f64::MAX, f64::min);
            assert!(ecart < 1.6 && mal < 0.12, "{apres:?} {mal}");
        }
    }

    #[test]
    fn une_ligne_faible_ne_prend_pas_la_place_des_autres() {
        let (l, mal, m) = simule_de((0..3).map(|_| Ligne::new(3, None)).collect(), 14e6, &[1.5e6, 90e6, 90e6], 600, true, 0);
        println!("faible {m:.0?} mal {mal:.2} crans {:?}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
        assert!(m[1] > 4e6 && m[2] > 4e6, "{m:?}");
    }

    #[test]
    fn box_de_14_megas_a_quatre() {
        let (l, mal) = simule(14e6, &[90e6; 4], 300);
        let total: f64 = l.iter().map(|x| x.permis.min(ideal(CRANS[x.cran].0, Codec::H264))).sum();
        assert!(mal < 0.12, "trop de coupures : {mal}");
        assert!((7e6..17e6).contains(&total), "total {total}");
        assert!(l.iter().all(|x| CRANS[x.cran].0 >= 720), "{:?}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
    }

    #[test]
    fn plutot_720p_a_30_que_540p_a_60() {
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            assert_eq!(CRANS[cran(2.2e6, codec, 0)].0, 720);
        }
        assert_eq!(CRANS[cran(2.2e6, Codec::H264, 0)], (720, true));
        assert_eq!(CRANS[cran(1e6, Codec::H264, 4)], (540, true));
    }

    /// Une vraie fibre, et des trous de wifi de 3 secondes chez deux potes, aux moments donnes.
    /// Rend, pour chacun, les secondes passees sous le 1080p60 apres le premier trou.
    fn avec_des_trous(trous: &[u32]) -> Vec<u32> {
        let mut l: Vec<_> = (0..4).map(|_| Ligne::new(4, None)).collect();
        let mut bas = vec![0; 4];
        for t in 0..600 {
            for (i, x) in l.iter_mut().enumerate() {
                let envoi = x.permis.min(ideal(CRANS[x.cran].0.min(1080), Codec::H264) * if CRANS[x.cran].1 { DEMI } else { 1.0 });
                let dans = |d: u32| i >= 2 && trous.iter().any(|&h| (h..h + d).contains(&t));
                let passe = if dans(3) { envoi * 0.4 } else { envoi };
                x.seconde(&Lien { rtt_ms: 30.0, direct: true, mbps: (passe / 1e6) as f32, retard_ms: 0.0, sature: dans(5) }, Codec::H264, envoi);
                bas[i] += (t > trous[0] && CRANS[x.cran].0 < 1080) as u32;
            }
            equilibre(&mut l.iter_mut().map(|x| (x, ideal(1080, Codec::H264))).collect::<Vec<_>>());
        }
        bas
    }

    #[test]
    fn un_accroc_ne_punit_pas_longtemps() {
        let (seul, debut, souvent) = (avec_des_trous(&[60]), avec_des_trous(&[5]), avec_des_trous(&[5, 65, 125, 185, 245]));
        println!("sous le 1080p60 : en pleine partie {seul:?}, au debut {debut:?}, cinq fois {souvent:?}");
        assert!(seul.iter().all(|&s| s < 45) && debut.iter().all(|&s| s < 60) && souvent.iter().all(|&s| s < 130));
    }

    #[test]
    fn fibre_monte_en_1440p() {
        let (l, mal) = simule(300e6, &[200e6; 4], 90);
        assert!(l.iter().all(|x| x.cran == 4) && mal == 0.0, "{:?} {mal}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
    }

    #[test]
    fn une_ligne_faible_ne_gene_pas_les_autres() {
        let (l, _, m) = simule_de((0..3).map(|_| Ligne::new(3, None)).collect(), 300e6, &[2e6, 200e6, 200e6], 180, true, 0);
        println!("fibre et une ligne faible {m:.0?} crans {:?}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
        assert!(m[0] > 1e6 && m[1] > 18e6 && m[2] > 18e6, "{m:?}");
    }

    /// Un pote seul, a qui il manque un peu pour le debit genereux : un essai, et on n'y revient pas.
    #[test]
    fn le_petit_plus_ne_fait_pas_geler() {
        for box_ in [7e6, 15e6, 18e6, 25e6, 100e6] {
            let (l, mal, m) = simule_de(vec![Ligne::new(1, None)], box_, &[200e6], 400, true, 0);
            println!("ligne {box_:.0} : {:.0} cran {} mal {mal:.2} aise {}", m[0], l[0].cran, l[0].aise);
            assert!(mal < 0.08 && m[0] > (box_ * 0.55).min(20e6), "{box_} {m:?} {mal}");
        }
    }

    /// A quatre, l'image plus riche est pour les grosses box ; les autres n'y perdent rien.
    #[test]
    fn a_quatre_selon_la_box() {
        for box_ in [30e6, 45e6, 60e6, 75e6, 100e6, 130e6, 468e6] {
            let suite = |secondes| simule_de((0..4).map(|_| Ligne::new(4, None)).collect(), box_, &[300e6; 4], secondes, true, 0);
            let pire = (1..=6).map(|m| suite(m * 60).1).fold(0.0, f64::max);
            let (l, _, m) = suite(360);
            println!("box {box_:.0} : {m:.0?} crans {:?} pire minute {pire:.2}", l.iter().map(|x| x.cran).collect::<Vec<_>>());
            assert!(pire < 0.2 && m.iter().sum::<f64>() > (box_ * 0.5).min(100e6), "{box_} {m:?} {pire}");
        }
    }

    #[test]
    fn on_se_souvient_de_sa_ligne() {
        // ligne de 3 Mb/s : secondes de gel au debut, sans puis avec la memoire
        let gel = |l: Ligne| {
            let mut l = vec![l];
            let mut mauvaises = 0.0;
            for _ in 0..15 {
                let (n, mal, _) = simule_de(l, 3e6, &[200e6], 1, true, 0);
                l = n;
                mauvaises += mal * 60.0;
            }
            mauvaises
        };
        let (l, _, _) = simule_de(vec![Ligne::new(1, None)], 3e6, &[200e6], 300, true, 0);
        let su = l[0].tenu().unwrap();
        let (sans, avec) = (gel(Ligne::new(1, None)), gel(Ligne::new(1, Some(su))));
        println!("retenu {su:.0}, secondes qui coincent au debut : {sans} puis {avec}");
        assert!((1e6..3.6e6).contains(&su) && avec <= sans && sans < 4.0);
        assert!(CRANS[Ligne::new(4, Some(30e6)).cran].0 == 1080 && CRANS[Ligne::new(4, None).cran].0 == 720);
    }

    #[test]
    fn meme_reseau_sans_limite() {
        let mut l = Ligne::new(4, None);
        l.seconde(&Lien { rtt_ms: 1.0, direct: true, mbps: 1.0, retard_ms: 0.0, sature: false }, Codec::H264, 5e6);
        assert!(l.proche && l.cran == 4);
    }
}
