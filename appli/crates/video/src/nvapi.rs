//! Les structures de nvEncodeAPI.h (Video Codec SDK 12.1, donc drivers 531 et plus récents), recopiées à la main :
//! juste ce qui sert. Les tailles et les positions sont vérifiées par le test en bas.
#![allow(non_camel_case_types, non_snake_case)]
use std::ffi::{c_char, c_void};
use windows::core::GUID;

pub type Ptr = *mut c_void;
pub type Statut = u32;

pub const VERSION_API: u32 = 12 | (1 << 24);
const fn ver(v: u32) -> u32 {
    VERSION_API | (v << 16) | (7 << 28)
}
pub const VER_CAPS: u32 = ver(1);
pub const VER_CONFIG: u32 = ver(8) | (1 << 31);
pub const VER_INIT: u32 = ver(6) | (1 << 31);
pub const VER_RECONF: u32 = ver(1) | (1 << 31);
pub const VER_PRESET: u32 = ver(4) | (1 << 31);
pub const VER_PIC: u32 = ver(6) | (1 << 31);
pub const VER_LOCK: u32 = ver(1) | (1 << 31);
pub const VER_BITS: u32 = ver(1);
pub const VER_MAP: u32 = ver(4);
pub const VER_REG: u32 = ver(4);
pub const VER_EVENT: u32 = ver(1);
pub const VER_SESSION: u32 = ver(1);
pub const VER_LISTE: u32 = ver(2);

pub const H264: GUID = GUID::from_u128(0x6bc82762_4e63_4ca4_aa85_1e50f321f6bf);
pub const HEVC: GUID = GUID::from_u128(0x790cdc88_4522_4d7b_9425_bda9975f7603);
pub const AV1: GUID = GUID::from_u128(0x0a352289_0aa7_4759_862d_5d15cd16d254);
pub const PROFIL_H264_HIGH: GUID = GUID::from_u128(0xe7cbc309_4f7a_4b89_af2a_d537c92be310);
pub const PROFIL_HEVC_MAIN: GUID = GUID::from_u128(0xb514c39a_b55b_40fa_878f_f1253b4dfdec);
pub const PROFIL_AV1_MAIN: GUID = GUID::from_u128(0x5f2a39f5_f14e_4f95_9a9e_b76d568fcf97);
/// P1 (rapide) à P7 (beau).
pub const PRESETS: [GUID; 7] = [
    GUID::from_u128(0xfc0a8d3e_45f8_4cf8_80c7_298871590ebf),
    GUID::from_u128(0xf581cfb8_88d6_4381_93f0_df13f9c27dab),
    GUID::from_u128(0x36850110_3a07_441f_94d5_3670631f91f6),
    GUID::from_u128(0x90a7b826_df06_4862_b9d2_cd6d73a08681),
    GUID::from_u128(0x21c6e6b4_297a_4cba_998f_b6cbde72ade3),
    GUID::from_u128(0x8e75c279_6299_4ab6_8302_0b215a335cf5),
    GUID::from_u128(0x84848c12_6f71_4c13_931b_53e283f57974),
];
pub const TUNE_ULL: u32 = 3;
pub const FMT_NV12: u32 = 1;
pub const RC_CBR: u32 = 2;
pub const PIC_FORCE_IDR: u32 = 2;
pub const PIC_PARAMS: u32 = 4;
pub const TYPE_IDR: u32 = 3;
pub const CAPS_LARGEUR_MAX: u32 = 16;
pub const CAPS_HAUTEUR_MAX: u32 = 17;
pub const CAPS_ASYNC: u32 = 30;

// champs de bits de NV_ENC_RC_PARAMS
pub const RC_AQ: u32 = 1 << 3;
pub const RC_AQ_TEMPOREL: u32 = 1 << 8;
pub const RC_SANS_DELAI: u32 = 1 << 9;
pub const RC_AQ_FORCE: u32 = 12; // décalage, 4 bits

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Qp {
    pub p: u32,
    pub b: u32,
    pub i: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RcParams {
    pub version: u32,
    pub mode: u32,
    pub const_qp: Qp,
    pub debit_moyen: u32,
    pub debit_max: u32,
    pub vbv: u32,
    pub vbv_depart: u32,
    pub bits: u32,
    pub min_qp: Qp,
    pub max_qp: Qp,
    pub qp_depart: Qp,
    pub couches: u32,
    pub qp_couches: [u8; 8],
    pub qualite: u8,
    pub qualite_lsb: u8,
    pub lookahead: u16,
    pub echelle_cle: u8,
    pub dc_y: i8,
    pub dc_u: i8,
    pub dc_v: i8,
    pub qp_map: u32,
    pub passes: u32,
    pub alpha: u32,
    pub cb: i8,
    pub cr: i8,
    pub reserve2: u16,
    pub reserve: [u32; 4],
}

/// Couleurs et compagnie, écrit dans le SPS (même structure pour H264 et HEVC).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vui {
    pub overscan_present: u32,
    pub overscan: u32,
    pub signal_present: u32,
    pub format: u32,
    pub plage_complete: u32,
    pub couleurs_presentes: u32,
    pub primaires: u32,
    pub transfert: u32,
    pub matrice: u32,
    pub chroma_present: u32,
    pub chroma_haut: u32,
    pub chroma_bas: u32,
    pub restriction: u32,
    pub cadence_presente: u32,
    pub cadence_num: u32,
    pub cadence_echelle: u32,
    pub reserve: [u32; 12],
}

pub const H264_AUD: u32 = 1 << 6;
pub const H264_REPETE_SPS: u32 = 1 << 12;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConfigH264 {
    pub bits: u32,
    pub niveau: u32,
    pub periode_idr: u32,
    pub plans_separes: u32,
    pub sans_deblocage: u32,
    pub couches: u32,
    pub sps: u32,
    pub pps: u32,
    pub transformee: u32,
    pub fmo: u32,
    pub bdirect: u32,
    pub entropie: u32,
    pub stereo: u32,
    pub intra_periode: u32,
    pub intra_nb: u32,
    pub refs_max: u32,
    pub mode_tranche: u32,
    pub tranches: u32,
    pub vui: Vui,
    pub ltr_nb: u32,
    pub ltr_mode: u32,
    pub chroma: u32,
    pub couches_max: u32,
    pub b_ref: u32,
    pub refs_l0: u32,
    pub refs_l1: u32,
    pub reserve1: [u32; 267],
    pub reserve2: [Ptr; 64],
}

pub const HEVC_AUD: u32 = 1 << 4;
pub const HEVC_REPETE_SPS: u32 = 1 << 7;
pub const HEVC_CHROMA_420: u32 = 1 << 9;
pub const HEVC_CHROMA_MASQUE: u32 = 3 << 9;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConfigHevc {
    pub niveau: u32,
    pub tier: u32,
    pub cu_min: u32,
    pub cu_max: u32,
    pub bits: u32,
    pub periode_idr: u32,
    pub intra_periode: u32,
    pub intra_nb: u32,
    pub refs_max: u32,
    pub ltr_nb: u32,
    pub vps: u32,
    pub sps: u32,
    pub pps: u32,
    pub mode_tranche: u32,
    pub tranches: u32,
    pub couches_max: u32,
    pub vui: Vui,
    pub ltr_mode: u32,
    pub b_ref: u32,
    pub refs_l0: u32,
    pub refs_l1: u32,
    pub reserve1: [u32; 214],
    pub reserve2: [Ptr; 64],
}

pub const AV1_ANNEXB: u32 = 1;
pub const AV1_REPETE_SEQ: u32 = 1 << 5;
pub const AV1_CHROMA_420: u32 = 1 << 7;
pub const AV1_CHROMA_MASQUE: u32 = 3 << 7;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConfigAv1 {
    pub niveau: u32,
    pub tier: u32,
    pub part_min: u32,
    pub part_max: u32,
    pub bits: u32,
    pub periode_idr: u32,
    pub intra_periode: u32,
    pub intra_nb: u32,
    pub refs_max: u32,
    pub tuiles_col: u32,
    pub tuiles_lig: u32,
    pub tuiles_l: *mut u32,
    pub tuiles_h: *mut u32,
    pub couches_max: u32,
    pub primaires: u32,
    pub transfert: u32,
    pub matrice: u32,
    pub plage_complete: u32,
    pub chroma_position: u32,
    pub b_ref: u32,
    pub grain: Ptr,
    pub refs_avant: u32,
    pub refs_arriere: u32,
    pub reserve1: [u32; 235],
    pub reserve2: [Ptr; 62],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union ConfigCodec {
    pub h264: ConfigH264,
    pub hevc: ConfigHevc,
    pub av1: ConfigAv1,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Config {
    pub version: u32,
    pub profil: GUID,
    pub gop: u32,
    pub intervalle_p: i32,
    pub mono: u32,
    pub champ: u32,
    pub precision: u32,
    pub rc: RcParams,
    pub codec: ConfigCodec,
    pub reserve: [u32; 278],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Init {
    pub version: u32,
    pub codec: GUID,
    pub preset: GUID,
    pub w: u32,
    pub h: u32,
    pub dar_w: u32,
    pub dar_h: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub asynchrone: u32,
    pub ptd: u32,
    pub bits: u32,
    pub prive_taille: u32,
    pub prive: Ptr,
    pub config: *mut Config,
    pub w_max: u32,
    pub h_max: u32,
    pub indices_me: [[u32; 4]; 2],
    pub tune: u32,
    pub format: u32,
    pub etats: u32,
    pub stats: u32,
    pub reserve: [u32; 285],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Reconf {
    pub version: u32,
    pub init: Init,
    pub bits: u32, // bit0 = tout remettre à zéro, bit1 = image clé
}

#[repr(C)]
pub struct Preset {
    pub version: u32,
    pub config: Config,
    pub reserve1: [u32; 255],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
pub struct Caps {
    pub version: u32,
    pub quoi: u32,
    pub reserve: [u32; 62],
}

#[repr(C)]
pub struct Session {
    pub version: u32,
    pub type_carte: u32,
    pub carte: Ptr,
    pub reserve: Ptr,
    pub api: u32,
    pub reserve1: [u32; 253],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
pub struct Tampon {
    pub version: u32,
    pub taille: u32,
    pub tas: u32,
    pub reserve: u32,
    pub tampon: Ptr,
    pub donnees: Ptr,
    pub reserve1: [u32; 58],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
pub struct Evt {
    pub version: u32,
    pub reserve: u32,
    pub evenement: Ptr,
    pub reserve1: [u32; 253],
    pub reserve2: [Ptr; 64],
}

#[repr(C)]
pub struct Ressource {
    pub version: u32,
    pub genre: u32,
    pub w: u32,
    pub h: u32,
    pub pas: u32,
    pub sous: u32,
    pub ressource: Ptr,
    pub enregistree: Ptr,
    pub format: u32,
    pub usage: u32,
    pub barriere: Ptr,
    pub chroma: [u32; 2],
    pub reserve1: [u32; 245],
    pub reserve2: [Ptr; 61],
}

#[repr(C)]
pub struct Branchement {
    pub version: u32,
    pub sous: u32,
    pub obsolete: Ptr,
    pub enregistree: Ptr,
    pub branchee: Ptr,
    pub format: u32,
    pub reserve1: [u32; 251],
    pub reserve2: [Ptr; 63],
}

#[repr(C)]
pub struct Pic {
    pub version: u32,
    pub w: u32,
    pub h: u32,
    pub pas: u32,
    pub drapeaux: u32,
    pub idx: u32,
    pub pts: u64,
    pub duree: u64,
    pub entree: Ptr,
    pub sortie: Ptr,
    pub evenement: Ptr,
    pub format: u32,
    pub structure: u32,
    pub genre: u32,
    pub codec: [u64; 194], // union NV_ENC_CODEC_PIC_PARAMS : que des zéros pour nous
    pub indices_me: [[u32; 4]; 2],
    pub me: Ptr,
    pub reserve1: [u32; 6],
    pub reserve2: [Ptr; 2],
    pub qp_delta: Ptr,
    pub qp_delta_taille: u32,
    pub reserve_bits: u32,
    pub me_dist: [u16; 2],
    pub alpha: Ptr,
    pub me_sb: Ptr,
    pub me_sb_nb: u32,
    pub etat: u32,
    pub recon: Ptr,
    pub reserve3: [u32; 284],
    pub reserve4: [Ptr; 57],
}

#[repr(C)]
pub struct Lecture {
    pub version: u32,
    pub bits: u32,
    pub tampon: Ptr,
    pub tranches: *mut u32,
    pub idx: u32,
    pub statut: u32,
    pub nb_tranches: u32,
    pub taille: u32,
    pub pts: u64,
    pub duree: u64,
    pub donnees: *const u8,
    pub genre: u32,
    pub structure: u32,
    pub qp_moyen: u32,
    pub satd: u32,
    pub ltr_idx: u32,
    pub ltr_masque: u32,
    pub temporel: u32,
    pub mb_intra: u32,
    pub mb_inter: u32,
    pub mv_x: i32,
    pub mv_y: i32,
    pub alpha: u32,
    pub stats_taille: u32,
    pub stats: Ptr,
    pub idx_affiche: u32,
    pub reserve1: [u32; 220],
    pub reserve2: [Ptr; 63],
    pub reserve3: [u32; 8],
}

type F1 = unsafe extern "system" fn(Ptr) -> Statut;
type F2<T> = unsafe extern "system" fn(Ptr, *mut T) -> Statut;
type FP = unsafe extern "system" fn(Ptr, Ptr) -> Statut;

/// NV_ENCODE_API_FUNCTION_LIST : les fonctions qu'on n'appelle pas restent de simples pointeurs.
#[repr(C)]
pub struct Fonctions {
    pub version: u32,
    pub reserve: u32,
    pub ouvre_vieux: Ptr,
    pub nb_codecs: Option<F2<u32>>,
    pub nb_profils: Ptr,
    pub profils: Ptr,
    pub codecs: Option<unsafe extern "system" fn(Ptr, *mut GUID, u32, *mut u32) -> Statut>,
    pub nb_formats: Ptr,
    pub formats: Ptr,
    pub caps: Option<unsafe extern "system" fn(Ptr, GUID, *mut Caps, *mut i32) -> Statut>,
    pub nb_presets: Ptr,
    pub presets: Ptr,
    pub preset_vieux: Ptr,
    pub init: Option<F2<Init>>,
    pub entree_cree: Ptr,
    pub entree_detruit: Ptr,
    pub tampon_cree: Option<F2<Tampon>>,
    pub tampon_detruit: Option<FP>,
    pub encode: Option<F2<Pic>>,
    pub lit: Option<F2<Lecture>>,
    pub rend: Option<FP>,
    pub entree_lit: Ptr,
    pub entree_rend: Ptr,
    pub stats: Ptr,
    pub params_sequence: Ptr,
    pub evt_ajoute: Option<F2<Evt>>,
    pub evt_retire: Option<F2<Evt>>,
    pub branche: Option<F2<Branchement>>,
    pub debranche: Option<FP>,
    pub detruit: Option<F1>,
    pub invalide_refs: Ptr,
    pub ouvre: Option<unsafe extern "system" fn(*mut Session, *mut Ptr) -> Statut>,
    pub enregistre: Option<F2<Ressource>>,
    pub oublie: Option<FP>,
    pub reconfigure: Option<F2<Reconf>>,
    pub reserve1: Ptr,
    pub mv_cree: Ptr,
    pub mv_detruit: Ptr,
    pub mv_seul: Ptr,
    pub erreur: Option<unsafe extern "system" fn(Ptr) -> *const c_char>,
    pub cuda: Ptr,
    pub preset: Option<unsafe extern "system" fn(Ptr, GUID, GUID, u32, *mut Preset) -> Statut>,
    pub params_ex: Ptr,
    pub etat: Ptr,
    pub lookahead: Ptr,
    pub reserve2: [Ptr; 275],
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Valeurs tirées du vrai nvEncodeAPI.h (bindgen, Windows x64).
    #[test]
    fn tailles() {
        assert_eq!(size_of::<RcParams>(), 128);
        assert_eq!(offset_of!(RcParams, debit_moyen), 20);
        assert_eq!(offset_of!(RcParams, vbv), 28);
        assert_eq!(offset_of!(RcParams, bits), 36);
        assert_eq!(offset_of!(RcParams, min_qp), 40);
        assert_eq!(offset_of!(RcParams, lookahead), 90);
        assert_eq!(offset_of!(RcParams, echelle_cle), 92);
        assert_eq!(offset_of!(RcParams, passes), 100);
        assert_eq!(size_of::<Vui>(), 112);
        assert_eq!(offset_of!(Vui, plage_complete), 16);
        assert_eq!(offset_of!(Vui, primaires), 24);
        assert_eq!(offset_of!(Vui, matrice), 32);
        assert_eq!(offset_of!(Vui, restriction), 48);
        assert_eq!(offset_of!(Vui, cadence_echelle), 60);
        assert_eq!(size_of::<ConfigH264>(), 1792);
        assert_eq!(offset_of!(ConfigH264, niveau), 4);
        assert_eq!(offset_of!(ConfigH264, periode_idr), 8);
        assert_eq!(offset_of!(ConfigH264, entropie), 44);
        assert_eq!(offset_of!(ConfigH264, refs_max), 60);
        assert_eq!(offset_of!(ConfigH264, mode_tranche), 64);
        assert_eq!(offset_of!(ConfigH264, vui), 72);
        assert_eq!(offset_of!(ConfigH264, chroma), 192);
        assert_eq!(offset_of!(ConfigH264, refs_l0), 204);
        assert_eq!(size_of::<ConfigHevc>(), 1560);
        assert_eq!(offset_of!(ConfigHevc, bits), 16);
        assert_eq!(offset_of!(ConfigHevc, periode_idr), 20);
        assert_eq!(offset_of!(ConfigHevc, refs_max), 32);
        assert_eq!(offset_of!(ConfigHevc, vui), 64);
        assert_eq!(offset_of!(ConfigHevc, refs_l0), 184);
        assert_eq!(size_of::<ConfigAv1>(), 1552);
        assert_eq!(offset_of!(ConfigAv1, bits), 16);
        assert_eq!(offset_of!(ConfigAv1, periode_idr), 20);
        assert_eq!(offset_of!(ConfigAv1, refs_max), 32);
        assert_eq!(offset_of!(ConfigAv1, tuiles_l), 48);
        assert_eq!(offset_of!(ConfigAv1, primaires), 68);
        assert_eq!(offset_of!(ConfigAv1, plage_complete), 80);
        assert_eq!(offset_of!(ConfigAv1, chroma_position), 84);
        assert_eq!(offset_of!(ConfigAv1, grain), 96);
        assert_eq!(offset_of!(ConfigAv1, refs_avant), 104);
        assert_eq!(size_of::<Config>(), 3584);
        assert_eq!(offset_of!(Config, profil), 4);
        assert_eq!(offset_of!(Config, gop), 20);
        assert_eq!(offset_of!(Config, intervalle_p), 24);
        assert_eq!(offset_of!(Config, champ), 32);
        assert_eq!(offset_of!(Config, rc), 40);
        assert_eq!(offset_of!(Config, codec), 168);
        assert_eq!(offset_of!(Config, reserve2), 3072);
        assert_eq!(size_of::<Init>(), 1808);
        assert_eq!(offset_of!(Init, codec), 4);
        assert_eq!(offset_of!(Init, preset), 20);
        assert_eq!(offset_of!(Init, w), 36);
        assert_eq!(offset_of!(Init, fps_num), 52);
        assert_eq!(offset_of!(Init, asynchrone), 60);
        assert_eq!(offset_of!(Init, ptd), 64);
        assert_eq!(offset_of!(Init, bits), 68);
        assert_eq!(offset_of!(Init, config), 88);
        assert_eq!(offset_of!(Init, w_max), 96);
        assert_eq!(offset_of!(Init, tune), 136);
        assert_eq!(offset_of!(Init, format), 140);
        assert_eq!(size_of::<Reconf>(), 1824);
        assert_eq!(offset_of!(Reconf, init), 8);
        assert_eq!(offset_of!(Reconf, bits), 1816);
        assert_eq!(size_of::<Preset>(), 5128);
        assert_eq!(offset_of!(Preset, config), 8);
        assert_eq!(size_of::<Caps>(), 256);
        assert_eq!(offset_of!(Caps, quoi), 4);
        assert_eq!(size_of::<Session>(), 1552);
        assert_eq!(offset_of!(Session, type_carte), 4);
        assert_eq!(offset_of!(Session, carte), 8);
        assert_eq!(offset_of!(Session, api), 24);
        assert_eq!(size_of::<Tampon>(), 776);
        assert_eq!(offset_of!(Tampon, tampon), 16);
        assert_eq!(size_of::<Evt>(), 1544);
        assert_eq!(offset_of!(Evt, evenement), 8);
        assert_eq!(size_of::<Ressource>(), 1536);
        assert_eq!(offset_of!(Ressource, genre), 4);
        assert_eq!(offset_of!(Ressource, w), 8);
        assert_eq!(offset_of!(Ressource, ressource), 24);
        assert_eq!(offset_of!(Ressource, enregistree), 32);
        assert_eq!(offset_of!(Ressource, format), 40);
        assert_eq!(offset_of!(Ressource, usage), 44);
        assert_eq!(offset_of!(Ressource, chroma), 56);
        assert_eq!(size_of::<Branchement>(), 1544);
        assert_eq!(offset_of!(Branchement, enregistree), 16);
        assert_eq!(offset_of!(Branchement, branchee), 24);
        assert_eq!(offset_of!(Branchement, format), 32);
        assert_eq!(size_of::<Pic>(), 3360);
        assert_eq!(offset_of!(Pic, drapeaux), 16);
        assert_eq!(offset_of!(Pic, pts), 24);
        assert_eq!(offset_of!(Pic, entree), 40);
        assert_eq!(offset_of!(Pic, sortie), 48);
        assert_eq!(offset_of!(Pic, evenement), 56);
        assert_eq!(offset_of!(Pic, format), 64);
        assert_eq!(offset_of!(Pic, structure), 68);
        assert_eq!(offset_of!(Pic, codec), 80);
        assert_eq!(offset_of!(Pic, qp_delta), 1712);
        assert_eq!(offset_of!(Pic, etat), 1756);
        assert_eq!(offset_of!(Pic, recon), 1760);
        assert_eq!(size_of::<Lecture>(), 1552);
        assert_eq!(offset_of!(Lecture, bits), 4);
        assert_eq!(offset_of!(Lecture, tampon), 8);
        assert_eq!(offset_of!(Lecture, taille), 36);
        assert_eq!(offset_of!(Lecture, pts), 40);
        assert_eq!(offset_of!(Lecture, donnees), 56);
        assert_eq!(offset_of!(Lecture, genre), 64);
        assert_eq!(offset_of!(Lecture, qp_moyen), 72);
        assert_eq!(offset_of!(Lecture, idx_affiche), 128);
        assert_eq!(size_of::<Fonctions>(), 2552);
        assert_eq!(offset_of!(Fonctions, codecs), 40);
        assert_eq!(offset_of!(Fonctions, caps), 64);
        assert_eq!(offset_of!(Fonctions, init), 96);
        assert_eq!(offset_of!(Fonctions, tampon_cree), 120);
        assert_eq!(offset_of!(Fonctions, encode), 136);
        assert_eq!(offset_of!(Fonctions, lit), 144);
        assert_eq!(offset_of!(Fonctions, rend), 152);
        assert_eq!(offset_of!(Fonctions, evt_ajoute), 192);
        assert_eq!(offset_of!(Fonctions, evt_retire), 200);
        assert_eq!(offset_of!(Fonctions, branche), 208);
        assert_eq!(offset_of!(Fonctions, debranche), 216);
        assert_eq!(offset_of!(Fonctions, detruit), 224);
        assert_eq!(offset_of!(Fonctions, ouvre), 240);
        assert_eq!(offset_of!(Fonctions, enregistre), 248);
        assert_eq!(offset_of!(Fonctions, oublie), 256);
        assert_eq!(offset_of!(Fonctions, reconfigure), 264);
        assert_eq!(offset_of!(Fonctions, erreur), 304);
        assert_eq!(offset_of!(Fonctions, preset), 320);
    }
}
