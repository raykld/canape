//! L'encodeur matériel des autres cartes (AMD, Intel...), et le secours pour NVIDIA : MFT asynchrone de Media Foundation.
use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use std::mem::ManuallyDrop;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface, Ref, implement};

use crate::Codec;
use crate::bits::{Params, est_cle};
use crate::carte::Carte;
use crate::encode::{Bits, Demande, Encodeur};
use crate::peintre::Nv12;

/// Transmet les événements de la MFT (« donne une image », « des bits sont prêts ») au thread de l'encodeur.
#[implement(IMFAsyncCallback)]
struct Rappel {
    source: IMFMediaEventGenerator,
    vers: Sender<MF_EVENT_TYPE>,
}

impl IMFAsyncCallback_Impl for Rappel_Impl {
    fn GetParameters(&self, _: *mut u32, _: *mut u32) -> windows::core::Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }

    fn Invoke(&self, r: Ref<IMFAsyncResult>) -> windows::core::Result<()> {
        unsafe {
            let e = self.source.EndGetEvent(r.as_ref())?;
            // plus personne n'écoute : on ne redemande rien, et tout se libère
            if self.vers.send(MF_EVENT_TYPE(e.GetType()? as i32)).is_ok() {
                self.source.BeginGetEvent(&windows::core::IUnknownImpl::to_interface::<IMFAsyncCallback>(self), None)?;
            }
        }
        Ok(())
    }
}

pub struct Mf {
    mft: IMFTransform,
    reglage: ICodecAPI,
    active: IMFActivate,
    _gestion: IMFDXGIDeviceManager,
    evts: Receiver<MF_EVENT_TYPE>,
    images: Vec<ID3D11Texture2D>,
    d: Demande,
    places: u32, // images que la MFT accepte tout de suite
    params: Params,
    fournit: bool, // la MFT apporte ses tampons de sortie
    taille: u32,
}
unsafe impl Send for Mf {}

const TAMPON_IMAGES: u32 = 2; // comme NVENC : une image ne doit jamais prendre toute la place

fn type_video(sous_type: &GUID, d: Demande) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sous_type)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (d.w as u64) << 32 | d.h as u64)?;
        t.SetUINT64(&MF_MT_FRAME_RATE, (d.fps as u64) << 32 | 1)?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

fn cherche(carte: &Carte, sous_type: &GUID) -> Result<IMFActivate> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.ok_or_else(|| anyhow!("pas d'attributs"))?;
        let luid = std::slice::from_raw_parts(&carte.luid as *const _ as *const u8, size_of_val(&carte.luid));
        a.SetBlob(&MFT_ENUM_ADAPTER_LUID, luid)?;
        let entree = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let sortie = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: *sous_type };
        let (mut liste, mut n) = (std::ptr::null_mut(), 0);
        MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&entree), Some(&sortie), &a, &mut liste, &mut n)?;
        let mut choix = None;
        for i in 0..n as usize {
            let x = std::ptr::read(liste.add(i)); // on prend possession de chacun, pour qu'ils soient bien libérés
            choix = choix.or(x);
        }
        CoTaskMemFree(Some(liste as _));
        choix.context("aucun encodeur matériel pour ce codec")
    }
}

impl Mf {
    pub fn new(carte: &Carte, images: &[Nv12], d: Demande) -> Result<Self> {
        unsafe {
            _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            static DEMARRE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if DEMARRE.get().is_none() {
                MFStartup(MF_VERSION, MFSTARTUP_LITE)?; // une fois pour toute la vie du programme
                _ = DEMARRE.set(());
            }
            let (sous_type, profil) = match d.codec {
                Codec::H264 => (MFVideoFormat_H264, eAVEncH264VProfile_High.0),
                Codec::Hevc => (MFVideoFormat_HEVC, eAVEncH265VProfile_Main_420_8.0),
                Codec::Av1 => (MFVideoFormat_AV1, eAVEncAV1VProfile_Main_420_8.0),
            };
            let active = cherche(carte, &sous_type)?;
            let mft: IMFTransform = active.ActivateObject()?;
            let a = mft.GetAttributes()?;
            if a.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) == 0 {
                bail!("encodeur matériel d'un ancien genre");
            }
            a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            _ = a.SetUINT32(&MF_LOW_LATENCY, 1);

            let (mut jeton, mut gestion) = (0, None);
            MFCreateDXGIDeviceManager(&mut jeton, &mut gestion)?;
            let gestion = gestion.ok_or_else(|| anyhow!("pas de gestionnaire D3D"))?;
            gestion.ResetDevice(&carte.dev, jeton)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gestion.as_raw() as usize).context("l'encodeur ne lit pas les textures")?;

            let reglage: ICodecAPI = mft.cast()?;
            // chaque carte ignore ce qu'elle ne connaît pas : aucun de ces refus n'est grave
            let regle = |g: &GUID, v: VARIANT| _ = reglage.SetValue(g, &v);
            regle(&CODECAPI_AVEncCommonRateControlMode, (eAVEncCommonRateControlMode_CBR.0 as u32).into());
            regle(&CODECAPI_AVEncCommonMeanBitRate, d.debit.into());
            regle(&CODECAPI_AVEncCommonBufferSize, (d.debit / d.fps.max(1) * TAMPON_IMAGES).into());
            regle(&CODECAPI_AVLowLatencyMode, true.into());
            regle(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
            regle(&CODECAPI_AVEncMPVGOPSize, 0x7fff_ffffu32.into());

            let sortie = type_video(&sous_type, d)?;
            sortie.SetUINT32(&MF_MT_AVG_BITRATE, d.debit)?;
            sortie.SetUINT32(&MF_MT_MPEG2_PROFILE, profil as u32)?;
            mft.SetOutputType(0, &sortie, 0).context("format de sortie refusé")?;
            mft.SetInputType(0, &type_video(&MFVideoFormat_NV12, d)?, 0).context("format d'entrée refusé")?;
            // certaines ne prennent ces deux-là qu'une fois les formats posés
            regle(&CODECAPI_AVEncCommonMeanBitRate, d.debit.into());
            regle(&CODECAPI_AVEncCommonBufferSize, (d.debit / d.fps.max(1) * TAMPON_IMAGES).into());

            let info = mft.GetOutputStreamInfo(0)?;
            let fournit = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
            let source: IMFMediaEventGenerator = mft.cast()?;
            let (vers, evts) = channel();
            let rappel: IMFAsyncCallback = Rappel { source: source.clone(), vers }.into();
            source.BeginGetEvent(&rappel, None)?;
            let mut params = Params::default();
            if let Ok(t) = mft.GetOutputCurrentType(0) {
                let mut b = vec![0; t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap_or(0) as usize];
                if !b.is_empty() && t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut b, None).is_ok() {
                    params.complete(d.codec, &b);
                }
            }
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let images = images.iter().map(|i| i.tex.clone()).collect();
            Ok(Self { mft, reglage, active, _gestion: gestion, evts, images, d, places: 0, params, fournit, taille: info.cbSize, })
        }
    }

    fn sort(&mut self, sortie: &mut dyn FnMut(Bits)) -> Result<()> {
        unsafe {
            let fourni = if self.fournit {
                None
            } else {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(self.taille.max(self.d.w * self.d.h * 2))?)?;
                Some(s)
            };
            let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: ManuallyDrop::new(fourni), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
            let mut statut = 0;
            let r = self.mft.ProcessOutput(0, &mut b, &mut statut);
            let [b] = b;
            let (echantillon, _evts) = (ManuallyDrop::into_inner(b.pSample), ManuallyDrop::into_inner(b.pEvents));
            if let Err(e) = r {
                if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                    return Ok(());
                }
                return Err(e).context("sortie de l'encodeur");
            }
            let s = echantillon.context("l'encodeur n'a rien rendu")?;
            let t = s.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            t.Lock(&mut p, None, Some(&mut n))?;
            let brut = Bytes::copy_from_slice(if p.is_null() { &[] } else { std::slice::from_raw_parts(p, n as usize) });
            t.Unlock()?;
            if !brut.is_empty() {
                let data = self.params.complete(self.d.codec, &brut).map_or(brut, Bytes::from);
                sortie(Bits { pts: s.GetSampleTime().unwrap_or(0) as u64 / 10, cle: est_cle(self.d.codec, &data), data });
            }
            Ok(())
        }
    }

    /// Attend le prochain événement et le traite. `None` : rien n'est venu à temps ; `Some(true)` : des bits sont sortis.
    fn suivant(&mut self, attente: Duration, sortie: &mut dyn FnMut(Bits)) -> Result<Option<bool>> {
        match self.evts.recv_timeout(attente) {
            Ok(e) if e == METransformNeedInput => self.places += 1,
            Ok(e) if e == METransformHaveOutput => {
                self.sort(sortie)?;
                return Ok(Some(true));
            }
            Ok(e) if e == MEError => bail!("l'encodeur a planté"),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("l'encodeur s'est arrêté"),
        }
        Ok(Some(false))
    }
}

impl Encodeur for Mf {
    fn encode(&mut self, i: usize, pts: u64, cle: bool, sortie: &mut dyn FnMut(Bits)) -> Result<()> {
        let limite = Instant::now() + Duration::from_secs(2);
        while self.places == 0 {
            if self.suivant(limite.saturating_duration_since(Instant::now()), sortie)?.is_none() {
                bail!("l'encodeur ne répond plus");
            }
        }
        unsafe {
            if cle {
                _ = self.reglage.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1u32.into());
            }
            let tex = self.images.get(i).ok_or_else(|| anyhow!("image inconnue"))?;
            let tampon = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)?;
            tampon.SetCurrentLength(self.d.w * self.d.h * 3 / 2)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&tampon)?;
            s.SetSampleTime(pts as i64 * 10)?;
            s.SetSampleDuration(10_000_000 / self.d.fps.max(1) as i64)?;
            self.places -= 1;
            self.mft.ProcessInput(0, &s, 0).context("image refusée")?;
        }
        // une image entrée = une image sortie. Une carte qui en garde une au chaud la rendra au tour d'après.
        let limite = Instant::now() + Duration::from_millis(100);
        while let Some(sorti) = self.suivant(limite.saturating_duration_since(Instant::now()), sortie)? {
            if sorti {
                break;
            }
        }
        Ok(())
    }

    fn regle(&mut self, debit: u32, fps: u32) -> Result<bool> {
        if fps != self.d.fps {
            return Ok(false);
        }
        self.d.debit = debit;
        unsafe {
            _ = self.reglage.SetValue(&CODECAPI_AVEncCommonBufferSize, &(debit / fps.max(1) * TAMPON_IMAGES).into());
            Ok(self.reglage.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &debit.into()).is_ok())
        }
    }

    fn nom(&self) -> &'static str {
        "Media Foundation"
    }
}

impl Drop for Mf {
    fn drop(&mut self) {
        unsafe {
            _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            _ = self.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                _ = s.Shutdown();
            }
            _ = self.active.ShutdownObject();
        }
    }
}
