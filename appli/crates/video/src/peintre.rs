//! Tout ce qui se dessine sur la carte : textures, nuanceurs, réduction et passage en NV12, aperçu.
use anyhow::{Result, anyhow, bail};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, PCSTR, s};

use crate::carte::Carte;

/// Une image RGB sur la carte, qu'on peut lire et sur laquelle on peut dessiner.
pub struct Toile {
    pub tex: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
    pub rtv: ID3D11RenderTargetView,
    pub w: u32,
    pub h: u32,
}

/// Une image prête pour un encodeur.
pub struct Nv12 {
    pub tex: ID3D11Texture2D,
    y: ID3D11RenderTargetView,
    uv: ID3D11RenderTargetView,
    pub w: u32,
    pub h: u32,
}

pub fn texture(carte: &Carte, w: u32, h: u32, format: DXGI_FORMAT, usage: D3D11_USAGE, lien: D3D11_BIND_FLAG, donnees: Option<&[u8]>) -> Result<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: lien.0 as u32,
        CPUAccessFlags: if usage == D3D11_USAGE_STAGING { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        MiscFlags: 0,
    };
    let init = donnees.map(|x| D3D11_SUBRESOURCE_DATA { pSysMem: x.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
    let mut t = None;
    unsafe { carte.dev.CreateTexture2D(&d, init.as_ref().map(|x| x as _), Some(&mut t))? };
    t.ok_or_else(|| anyhow!("texture refusée"))
}

pub fn vue_lecture(carte: &Carte, tex: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
    let mut v = None;
    unsafe { carte.dev.CreateShaderResourceView(tex, None, Some(&mut v))? };
    v.ok_or_else(|| anyhow!("vue refusée"))
}

fn vue_dessin(carte: &Carte, tex: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11RenderTargetView> {
    let d = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } },
    };
    let mut v = None;
    unsafe { carte.dev.CreateRenderTargetView(tex, Some(&d), Some(&mut v))? };
    v.ok_or_else(|| anyhow!("vue refusée"))
}

impl Toile {
    pub fn new(carte: &Carte, w: u32, h: u32, format: DXGI_FORMAT) -> Result<Self> {
        let tex = texture(carte, w, h, format, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET, None)?;
        Ok(Self { srv: vue_lecture(carte, &tex)?, rtv: vue_dessin(carte, &tex, format)?, tex, w, h })
    }
}

impl Nv12 {
    pub fn new(carte: &Carte, w: u32, h: u32) -> Result<Self> {
        let tex = texture(carte, w, h, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, None)?;
        Ok(Self { y: vue_dessin(carte, &tex, DXGI_FORMAT_R8_UNORM)?, uv: vue_dessin(carte, &tex, DXGI_FORMAT_R8G8_UNORM)?, tex, w, h })
    }
}

/// Les étapes entre l'écran et une taille d'image : rétrécie en largeur, puis en hauteur. Rien à faire à taille égale.
pub struct Reduction(Option<(Toile, Toile)>);

impl Reduction {
    pub fn new(carte: &Carte, de: (u32, u32), vers: (u32, u32)) -> Result<Self> {
        Ok(Self(if de == vers {
            None
        } else {
            let f = DXGI_FORMAT_R10G10B10A2_UNORM; // 10 bits, pour ne pas arrondir deux fois
            Some((Toile::new(carte, vers.0, de.1, f)?, Toile::new(carte, vers.0, vers.1, f)?))
        }))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Melange {
    Remplace,
    Alpha,
    Inverse,
}

pub struct Peintre {
    carte: Carte,
    plein: ID3D11VertexShader,
    largeur: ID3D11PixelShader,
    hauteur: ID3D11PixelShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    apercu: ID3D11PixelShader,
    pub redresse: ID3D11PixelShader,
    pub curseur: ID3D11PixelShader,
    mire: OnceCell<ID3D11PixelShader>, // le plus long à compiler : seulement si on s'en sert
    lisse: ID3D11SamplerState,
    constantes: ID3D11Buffer,
    alpha: ID3D11BlendState,
    inverse: ID3D11BlendState,
}

/// Compile un nuanceur, une seule fois pour toute la vie du programme.
fn compile(nom: &'static str) -> Result<Arc<Vec<u8>>> {
    static DEJA: Mutex<BTreeMap<&str, Arc<Vec<u8>>>> = Mutex::new(BTreeMap::new());
    let mut deja = DEJA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = deja.get(nom) {
        return Ok(c.clone());
    }
    let src = include_str!("nuanceurs.hlsl");
    let entree = format!("{nom}\0");
    let modele = if nom == "plein" { s!("vs_5_0") } else { s!("ps_5_0") };
    let (mut code, mut err) = (None, None);
    unsafe {
        let r = D3DCompile(src.as_ptr() as _, src.len(), None, None, None, PCSTR(entree.as_ptr()), modele, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut err));
        let lit = |b: &ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec();
        match (r, code) {
            (Ok(()), Some(c)) => Ok(deja.entry(nom).or_insert(Arc::new(lit(&c))).clone()),
            (r, _) => bail!("nuanceur {nom} refusé : {:?} {}", r.err(), err.as_ref().map(|e| String::from_utf8_lossy(&lit(e)).into_owned()).unwrap_or_default()),
        }
    }
}

fn pixel(carte: &Carte, nom: &'static str) -> Result<ID3D11PixelShader> {
    let mut p = None;
    unsafe { carte.dev.CreatePixelShader(&compile(nom)?, None, Some(&mut p))? };
    p.ok_or_else(|| anyhow!("nuanceur refusé"))
}

impl Peintre {
    pub fn new(carte: &Carte) -> Result<Self> {
        let dev = &carte.dev;
        let melange = |s, d| -> Result<ID3D11BlendState> {
            let mut b = D3D11_BLEND_DESC::default();
            b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: s,
                DestBlend: d,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut e = None;
            unsafe { dev.CreateBlendState(&b, Some(&mut e))? };
            e.ok_or_else(|| anyhow!("mélange refusé"))
        };
        unsafe {
            let (mut plein, mut lisse, mut constantes) = (None, None, None);
            dev.CreateVertexShader(&compile("plein")?, None, Some(&mut plein))?;
            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                ..Default::default()
            };
            dev.CreateSamplerState(&sd, Some(&mut lisse))?;
            let bd = D3D11_BUFFER_DESC { ByteWidth: 32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            dev.CreateBuffer(&bd, None, Some(&mut constantes))?;
            Ok(Self {
                plein: plein.ok_or_else(|| anyhow!("nuanceur refusé"))?,
                largeur: pixel(carte, "largeur")?,
                hauteur: pixel(carte, "hauteur")?,
                luma: pixel(carte, "luma")?,
                chroma: pixel(carte, "chroma")?,
                apercu: pixel(carte, "apercu")?,
                redresse: pixel(carte, "redresse")?,
                curseur: pixel(carte, "curseur")?,
                mire: OnceCell::new(),
                lisse: lisse.ok_or_else(|| anyhow!("échantillonneur refusé"))?,
                constantes: constantes.ok_or_else(|| anyhow!("tampon refusé"))?,
                alpha: melange(D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA)?,
                inverse: melange(D3D11_BLEND_INV_DEST_COLOR, D3D11_BLEND_INV_SRC_COLOR)?,
                carte: carte.clone(),
            })
        }
    }

    /// Un triangle qui couvre le rectangle `zone` (x, y, w, h) de la cible.
    pub fn dessine(&self, nuanceur: &ID3D11PixelShader, source: Option<&ID3D11ShaderResourceView>, cible: &ID3D11RenderTargetView, zone: [f32; 4], c: [f32; 8], m: Melange) {
        let ctx = &self.carte.ctx;
        unsafe {
            self.carte.verrou.Enter(); // les encodeurs se servent du même contexte
            ctx.UpdateSubresource(&self.constantes, 0, None, c.as_ptr() as _, 0, 0);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.plein, None);
            ctx.PSSetShader(nuanceur, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constantes.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.lisse.clone())]));
            ctx.PSSetShaderResources(0, Some(&[source.cloned()]));
            let v = D3D11_VIEWPORT { TopLeftX: zone[0], TopLeftY: zone[1], Width: zone[2], Height: zone[3], MinDepth: 0.0, MaxDepth: 1.0 };
            ctx.RSSetViewports(Some(&[v]));
            ctx.OMSetBlendState(
                match m {
                    Melange::Remplace => None,
                    Melange::Alpha => Some(&self.alpha),
                    Melange::Inverse => Some(&self.inverse),
                },
                None,
                u32::MAX,
            );
            ctx.OMSetRenderTargets(Some(&[Some(cible.clone())]), None);
            ctx.Draw(3, 0);
            // rien ne reste branché : la cible d'ici est la source de l'étape d'après
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
            self.carte.verrou.Leave();
        }
    }

    pub fn nv12(&self, r: &Reduction, src: &Toile, dst: &Nv12) {
        let passe = |n, src: &Toile, rtv, w: u32, h: u32| {
            let c = [src.w as f32, src.h as f32, w as f32, h as f32, 0.0, 0.0, 0.0, 0.0];
            self.dessine(n, Some(&src.srv), rtv, [0.0, 0.0, w as f32, h as f32], c, Melange::Remplace);
        };
        let src = match &r.0 {
            Some((mince, petite)) => {
                passe(&self.largeur, src, &mince.rtv, mince.w, mince.h);
                passe(&self.hauteur, mince, &petite.rtv, petite.w, petite.h);
                petite
            }
            None => src,
        };
        passe(&self.luma, src, &dst.y, dst.w, dst.h);
        passe(&self.chroma, src, &dst.uv, dst.w / 2, dst.h / 2);
    }

    pub fn apercu(&self, src: &Toile, dst: &Toile) {
        let c = [src.w as f32, src.h as f32, dst.w as f32, dst.h as f32, 0.0, 0.0, 0.0, 0.0];
        self.dessine(&self.apercu, Some(&src.srv), &dst.rtv, [0.0, 0.0, dst.w as f32, dst.h as f32], c, Melange::Remplace);
    }

    pub fn mire(&self, dst: &Toile, n: u32) -> Result<()> {
        let mire = match self.mire.get() {
            Some(m) => m,
            None => {
                let m = pixel(&self.carte, "mire")?;
                self.mire.get_or_init(|| m)
            }
        };
        let c = [dst.w as f32, dst.h as f32, 0.0, 0.0, f32::from_bits(n), 0.0, 0.0, 0.0];
        self.dessine(mire, None, &dst.rtv, [0.0, 0.0, dst.w as f32, dst.h as f32], c, Melange::Remplace);
        Ok(())
    }
}

/// Petite image RGBA pour l'hôte : dessinée, copiée, et lue quelques images plus tard pour ne jamais attendre la carte.
pub struct Apercu {
    toile: Toile,
    copie: ID3D11Texture2D,
    attend: bool,
}

impl Apercu {
    pub fn new(carte: &Carte, w: u32, h: u32) -> Result<Self> {
        let pw = w.min(480) & !1;
        let ph = ((h as u64 * pw as u64 / w.max(1) as u64) as u32 & !1).max(2);
        Ok(Self {
            toile: Toile::new(carte, pw, ph, DXGI_FORMAT_R8G8B8A8_UNORM)?,
            copie: texture(carte, pw, ph, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0), None)?,
            attend: false,
        })
    }

    pub fn demande(&mut self, p: &Peintre, src: &Toile) {
        if !self.attend {
            p.apercu(src, &self.toile);
            unsafe { p.carte.ctx.CopyResource(&self.copie, &self.toile.tex) };
            self.attend = true;
        }
    }

    pub fn recolte(&mut self, carte: &Carte) -> Option<(u16, u16, Vec<u8>)> {
        if !self.attend {
            return None;
        }
        let (w, h) = (self.toile.w as usize, self.toile.h as usize);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            if let Err(e) = carte.ctx.Map(&self.copie, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)) {
                self.attend = e.code() == windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
                return None;
            }
            let mut v = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w * 4));
            }
            carte.ctx.Unmap(&self.copie, 0);
            self.attend = false;
            Some((w as u16, h as u16, v))
        }
    }
}

/// Relit une image NV12 (pour les mesures seulement : ça bloque).
pub fn relit_nv12(carte: &Carte, src: &Nv12) -> Result<Vec<u8>> {
    let copie = texture(carte, src.w, src.h, DXGI_FORMAT_NV12, D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0), None)?;
    let (w, h) = (src.w as usize, src.h as usize);
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    let mut v = Vec::with_capacity(w * h * 3 / 2);
    unsafe {
        carte.ctx.CopyResource(&copie.cast::<ID3D11Resource>()?, &src.tex);
        carte.ctx.Map(&copie, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        for y in 0..h * 3 / 2 {
            v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w));
        }
        carte.ctx.Unmap(&copie, 0);
    }
    Ok(v)
}
