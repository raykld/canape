//! Copie de l'écran par DXGI Desktop Duplication, curseur dessiné par-dessus. Quand Windows coupe la copie (changement de
//! résolution, jeu qui passe en plein écran, écran en veille, fenêtre admin...), on garde la dernière image et on se rebranche.
use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use crate::carte::{Carte, Sortie, VraisPixels, maintenant, qpc_us, sorties};
use crate::peintre::{Melange, Peintre, Toile, texture, vue_lecture};

pub enum Prise {
    /// Une nouvelle image, affichée à cette heure-là.
    Neuve(u64),
    Rien,
}

pub struct Duplication {
    carte: Carte,
    id: String,
    dup: Option<IDXGIOutputDuplication>,
    pub vue: Toile,
    pub remplie: bool, // `vue` contient quelque chose
    droite: bool,      // simple copie possible : ni tournée, ni en HDR
    tour: u32,
    blanc: f32,
    curseur: Curseur,
    essai: u64,  // heure du prochain essai de branchement
    absent: u64, // depuis quand l'écran est introuvable (0 : il est là)
}

/// L'écran a changé de carte graphique : tout est à refaire.
#[derive(Debug)]
pub struct AutreCarte;

impl std::fmt::Display for AutreCarte {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("l'écran a changé de carte graphique")
    }
}
impl std::error::Error for AutreCarte {}

/// L'écran demandé (identifiant vide : le principal).
pub fn trouve(id: &str) -> Result<Option<Sortie>> {
    Ok(sorties()?.into_iter().find(|s| s.ecran.id == id || (id.is_empty() && s.ecran.principal)))
}

impl Duplication {
    pub fn new(carte: &Carte, s: &Sortie) -> Result<Self> {
        let mut d = Self {
            carte: carte.clone(),
            id: s.ecran.id.clone(),
            dup: None,
            vue: Toile::new(carte, s.ecran.w.max(2) as u32, s.ecran.h.max(2) as u32, DXGI_FORMAT_B8G8R8A8_UNORM)?,
            remplie: false,
            droite: true,
            tour: s.tour,
            blanc: s.blanc,
            curseur: Curseur::default(),
            essai: 0,
            absent: 0,
        };
        // écran verrouillé ou en veille à cet instant : ce n'est pas une raison pour refuser, l'image viendra
        _ = d.branche(s);
        Ok(d)
    }

    fn branche(&mut self, s: &Sortie) -> Result<()> {
        let _px = VraisPixels::new(); // exigé par DuplicateOutput1
        let o: IDXGIOutput5 = s.sortie.cast()?;
        let dup = unsafe { o.DuplicateOutput1(&self.carte.dev, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT])? };
        let d = unsafe { dup.GetDesc() };
        self.tour = (d.Rotation.0 as u32).saturating_sub(1) % 4;
        self.blanc = s.blanc;
        self.droite = self.tour == 0 && d.ModeDesc.Format == DXGI_FORMAT_B8G8R8A8_UNORM;
        let (w, h) = if self.tour % 2 == 1 { (d.ModeDesc.Height, d.ModeDesc.Width) } else { (d.ModeDesc.Width, d.ModeDesc.Height) };
        if (w, h) != (self.vue.w, self.vue.h) {
            self.vue = Toile::new(&self.carte, w.max(2), h.max(2), DXGI_FORMAT_B8G8R8A8_UNORM)?;
            self.remplie = false;
        }
        self.curseur.sous = None;
        self.dup = Some(dup);
        Ok(())
    }

    fn rebranche(&mut self) -> Result<()> {
        let t = maintenant();
        if t < self.essai {
            return Ok(());
        }
        self.essai = t + 200_000;
        // pendant que le driver redémarre, Windows peut ne plus lister aucun écran : on repassera
        let Ok(liste) = sorties() else { return Ok(()) };
        match liste.iter().find(|s| s.ecran.id == self.id) {
            Some(s) => {
                self.absent = 0;
                let Ok(d) = (unsafe { s.carte.GetDesc1() }) else { return Ok(()) };
                if (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart) != (self.carte.luid.LowPart, self.carte.luid.HighPart) {
                    bail!(AutreCarte);
                }
                _ = self.branche(s);
            }
            None if self.absent == 0 => self.absent = t,
            // en veille, un écran DisplayPort disparaît complètement : on lui laisse le temps, sauf si un autre a pris sa place
            None if t - self.absent > 30_000_000 && !liste.is_empty() => bail!("L'écran partagé a été débranché."),
            None => {}
        }
        Ok(())
    }

    /// L'image la plus récente, s'il y en a une nouvelle. N'attend jamais : AcquireNextFrame garde le verrou de la carte
    /// pendant qu'il attend, et les encodeurs restent coincés derrière (mesuré : jusqu'à 250 ms).
    pub fn prend(&mut self, p: &Peintre) -> Result<Prise> {
        if self.dup.is_none() {
            self.rebranche()?;
        }
        let Some(dup) = self.dup.clone() else { return Ok(Prise::Rien) };
        let mut i = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut r = None;
        match unsafe { dup.AcquireNextFrame(0, &mut i, &mut r) } {
            Ok(()) => {
                let prise = self.copie(p, &dup, &i, r);
                // rendue tout de suite : Windows prépare déjà la suivante, elle sera prête quand on viendra la chercher
                if unsafe { dup.ReleaseFrame() }.is_err() {
                    self.coupe();
                }
                prise
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(Prise::Rien),
            Err(_) => {
                self.coupe();
                Ok(Prise::Rien)
            }
        }
    }

    /// Lâche la copie en cours : on se rebranche au prochain passage.
    pub fn coupe(&mut self) {
        self.dup = None;
        self.essai = 0;
    }

    fn copie(&mut self, p: &Peintre, dup: &IDXGIOutputDuplication, i: &DXGI_OUTDUPL_FRAME_INFO, r: Option<IDXGIResource>) -> Result<Prise> {
        let bouge = self.curseur.lit(&self.carte, dup, i);
        if i.LastPresentTime != 0 {
            let tex: ID3D11Texture2D = r.context("image vide")?.cast()?;
            if self.droite {
                unsafe { self.carte.ctx.CopyResource(&self.vue.tex, &tex) };
            } else {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                unsafe { tex.GetDesc(&mut d) };
                let hdr = (d.Format == DXGI_FORMAT_R16G16B16A16_FLOAT) as u32 as f32;
                let (w, h) = (self.vue.w as f32, self.vue.h as f32);
                let c = [w, h, 0.0, 0.0, self.tour as f32, hdr, self.blanc, 0.0];
                p.dessine(&p.redresse, Some(&vue_lecture(&self.carte, &tex)?), &self.vue.rtv, [0.0, 0.0, w, h], c, Melange::Remplace);
            }
            self.remplie = true;
            self.curseur.sous = None;
        } else if !bouge {
            return Ok(Prise::Rien);
        }
        self.curseur.dessine(&self.carte, p, &self.vue)?;
        Ok(Prise::Neuve(qpc_us(i.LastPresentTime.max(i.LastMouseUpdateTime))))
    }
}

/// Le curseur : sa forme, sa place, et le bout d'écran qu'il cache (pour l'effacer sans recopier tout l'écran).
#[derive(Default)]
struct Curseur {
    visible: bool,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    couleur: Option<ID3D11ShaderResourceView>,
    inverse: Option<ID3D11ShaderResourceView>, // les pixels qui inversent ce qu'il y a dessous (curseur de texte)
    reserve: Option<(ID3D11Texture2D, u32, u32)>,
    sous: Option<(u32, u32, u32, u32)>,
    forme: Vec<u8>,
}

impl Curseur {
    /// Met à jour la place et la forme. Vrai si ce qu'on voit a changé.
    fn lit(&mut self, carte: &Carte, dup: &IDXGIOutputDuplication, i: &DXGI_OUTDUPL_FRAME_INFO) -> bool {
        let mut change = false;
        if i.LastMouseUpdateTime != 0 {
            let p = i.PointerPosition;
            let avant = (self.visible, self.x, self.y);
            self.visible = p.Visible.as_bool();
            if self.visible {
                (self.x, self.y) = (p.Position.x, p.Position.y);
            }
            change = avant != (self.visible, self.x, self.y);
        }
        if i.PointerShapeBufferSize > 0 {
            let mut s = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let mut n = 0;
            self.forme.resize(i.PointerShapeBufferSize as usize, 0);
            let lu = unsafe { dup.GetFramePointerShape(self.forme.len() as u32, self.forme.as_mut_ptr() as _, &mut n, &mut s) };
            if lu.is_ok() && self.change_forme(carte, &s).is_ok() {
                change = true;
            }
        }
        change
    }

    fn change_forme(&mut self, carte: &Carte, s: &DXGI_OUTDUPL_POINTER_SHAPE_INFO) -> Result<()> {
        let mono = s.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32;
        let (w, h, pas) = (s.Width as usize, if mono { s.Height as usize / 2 } else { s.Height as usize }, s.Pitch as usize);
        let largeur = if mono { w.div_ceil(8) } else { w * 4 };
        if w == 0 || h == 0 || w > 1024 || h > 1024 || pas < largeur || self.forme.len() < pas * s.Height as usize {
            bail!("forme de curseur bizarre");
        }
        let (mut coul, mut inv) = (vec![0u8; w * h * 4], vec![0u8; w * h * 4]);
        let mut inverse = false;
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                if mono {
                    let bit = |l: usize| self.forme[l * pas + x / 8] >> (7 - x % 8) & 1;
                    match (bit(y), bit(y + h)) {
                        (0, b) => coul[o..o + 4].copy_from_slice(&[b * 255, b * 255, b * 255, 255]),
                        (_, 1) => {
                            inv[o..o + 4].fill(255);
                            inverse = true;
                        }
                        _ => {}
                    }
                } else {
                    let v = &self.forme[y * pas + x * 4..][..4];
                    if s.Type != DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
                        coul[o..o + 4].copy_from_slice(v);
                    } else if v[3] == 0 {
                        coul[o..o + 4].copy_from_slice(&[v[0], v[1], v[2], 255]);
                    } else {
                        inv[o..o + 4].copy_from_slice(v);
                        inverse |= v[..3] != [0, 0, 0];
                    }
                }
            }
        }
        let vue = |d: &[u8]| -> Result<ID3D11ShaderResourceView> {
            vue_lecture(carte, &texture(carte, w as u32, h as u32, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE, Some(d))?)
        };
        self.couleur = Some(vue(&coul)?);
        self.inverse = if inverse { Some(vue(&inv)?) } else { None };
        (self.w, self.h) = (w as u32, h as u32);
        Ok(())
    }

    fn dessine(&mut self, carte: &Carte, p: &Peintre, vue: &Toile) -> Result<()> {
        let boite = |x: u32, y: u32, w: u32, h: u32| D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
        if let (Some((x, y, w, h)), Some((r, ..))) = (self.sous.take(), &self.reserve) {
            unsafe { carte.ctx.CopySubresourceRegion(&vue.tex, 0, x, y, 0, r, 0, Some(&boite(0, 0, w, h))) };
        }
        let Some(couleur) = self.couleur.as_ref().filter(|_| self.visible) else { return Ok(()) };
        // la partie du curseur qui tombe dans l'écran
        let (x0, y0) = (self.x.clamp(0, vue.w as i32), self.y.clamp(0, vue.h as i32));
        let (x1, y1) = (self.x.saturating_add(self.w as i32).clamp(0, vue.w as i32), self.y.saturating_add(self.h as i32).clamp(0, vue.h as i32));
        if x1 <= x0 || y1 <= y0 {
            return Ok(());
        }
        let (x, y, w, h) = (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
        if self.reserve.as_ref().is_none_or(|r| r.1 < w || r.2 < h) {
            let (rw, rh) = (self.w.max(64), self.h.max(64));
            self.reserve = Some((texture(carte, rw, rh, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, None)?, rw, rh));
        }
        if let Some((r, ..)) = &self.reserve {
            unsafe { carte.ctx.CopySubresourceRegion(r, 0, 0, 0, 0, &vue.tex, 0, Some(&boite(x, y, w, h))) };
            self.sous = Some((x, y, w, h));
        }
        let zone = [x as f32, y as f32, w as f32, h as f32];
        let c = [self.x as f32, self.y as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        p.dessine(&p.curseur, Some(couleur), &vue.rtv, zone, c, Melange::Alpha);
        if let Some(i) = &self.inverse {
            p.dessine(&p.curseur, Some(i), &vue.rtv, zone, c, Melange::Inverse);
        }
        Ok(())
    }
}
