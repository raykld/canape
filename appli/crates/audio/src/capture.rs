//! Le son de Windows, filtré par programme ("boucle par processus", Windows 10 2004 et plus).
use anyhow::{Context, Result, bail};
use std::mem::ManuallyDrop;
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, Interface, PCWSTR, Ref, implement};

/// COM pour le thread en cours, tant que ça existe.
pub struct Com(bool);
impl Com {
    pub fn new() -> Self {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Un évènement Windows, pour réveiller un thread.
pub struct Signal(pub HANDLE);
unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}
impl Signal {
    pub fn new(manuel: bool) -> Result<Self> {
        Ok(Signal(unsafe { CreateEventW(None, manuel, false, PCWSTR::null()) }?))
    }
    pub fn sonne(&self) {
        let _ = unsafe { SetEvent(self.0) };
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Un programme et tous ceux qu'il a lancés : on n'écoute qu'eux, ou tout sauf eux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cible {
    Seul(u32),
    Sauf(u32),
}

pub struct Capteur {
    client: IAudioClient,
    lecteur: IAudioCaptureClient,
    pub pret: Signal,
}
// les objets audio de Windows marchent depuis n'importe quel thread COM "multithread"
unsafe impl Send for Capteur {}

/// Un bout de son : stéréo 48 kHz flottant, vide si c'est du silence.
pub struct Morceau<'a> {
    pub son: &'a [f32],
    pub trames: usize,
    /// Heure de la première trame, en 100 ns (même horloge que QueryPerformanceCounter).
    pub heure: Option<u64>,
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Fini(mpsc::SyncSender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Fini_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.try_send(());
        Ok(())
    }
}

impl Capteur {
    /// Ouvre et démarre la capture (quelques dizaines de ms). Le thread doit avoir `Com`.
    pub fn ouvre(cible: Cible) -> Result<Capteur> {
        let (pid, mode) = match cible {
            Cible::Seul(p) => (p, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE),
            Cible::Sauf(p) => (p, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE),
        };
        let mut reglage = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: mode },
            },
        });
        // ManuallyDrop : sinon Windows essaierait de libérer `reglage`, qui est à nous
        let blob = BLOB { cbSize: size_of_val(&*reglage) as u32, pBlobData: &raw mut *reglage as *mut u8 };
        let p = Box::new(ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 { vt: VT_BLOB, Anonymous: PROPVARIANT_0_0_0 { blob }, ..Default::default() }),
            },
        }));
        let (tx, rx) = mpsc::sync_channel(1);
        let fini: IActivateAudioInterfaceCompletionHandler = Fini(tx).into();
        unsafe {
            let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&**p), &fini)
                .context("Windows refuse la capture par programme")?;
            if rx.recv_timeout(Duration::from_secs(5)).is_err() {
                std::mem::forget((reglage, p)); // il les lit peut-être encore
                bail!("le son de Windows ne répond pas");
            }
            let (mut hr, mut objet) = (HRESULT(0), None);
            op.GetActivateResult(&mut hr, &mut objet)?;
            hr.ok().context("Windows refuse la capture par programme")?;
            let client: IAudioClient = objet.context("capture vide")?.cast()?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // 200 ms de réserve : ça n'ajoute pas de retard, on lit dès que ça sonne
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000,
                0,
                &format,
                None,
            )?;
            let pret = Signal::new(false)?;
            client.SetEventHandle(pret.0)?;
            let lecteur = client.GetService()?;
            client.Start()?;
            Ok(Capteur { client, lecteur, pret })
        }
    }

    /// Donne tout ce qui est arrivé, sans attendre.
    pub fn lis(&self, mut f: impl FnMut(Morceau)) -> Result<()> {
        unsafe {
            while self.lecteur.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut drapeaux, mut heure) = (std::ptr::null_mut(), 0, 0, 0);
                self.lecteur.GetBuffer(&mut p, &mut n, &mut drapeaux, None, Some(&mut heure))?;
                let a = |d: _AUDCLNT_BUFFERFLAGS| drapeaux & d.0 as u32 != 0;
                let muet = a(AUDCLNT_BUFFERFLAGS_SILENT) || p.is_null();
                f(Morceau {
                    son: if muet { &[] } else { std::slice::from_raw_parts(p as *const f32, n as usize * 2) },
                    trames: n as usize,
                    heure: (!a(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) && heure > 0).then_some(heure),
                });
                self.lecteur.ReleaseBuffer(n)?;
            }
        }
        Ok(())
    }
}
impl Drop for Capteur {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}
