//! Um codificador que se comporta como os das placas de vídeo.
//!
//! O runner não tem placa. Este recebe imagens e entrega quadros por avisos, como elas, e por dentro usa o da
//! Microsoft. Os defeitos são os que fariam a pessoa ver uma imagem errada, atrasada ou nenhuma: a prova de abertura
//! tem de recusar todos.

use std::collections::VecDeque;
use std::mem::ManuallyDrop;

use kkvm_media::Quality;
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::IStream;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use super::*;
use crate::annexb;
use crate::win::decoder::Decoder;
use crate::win::encoder::{Compressor, Encoder, system_encoder};
use crate::win::media::{Agile, Media, read, take};

const SIZE: Size = (640, 360);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Good,
    /// Não lê texturas: as imagens vão pela memória comum.
    PlainMemory,
    /// Diz SPS e PPS só ao lado do vídeo.
    HeaderAside,

    /// Só entrega um quadro depois de receber o seguinte.
    HoldsOne,
    SwapsColors,
    IgnoresKey,
    KeysAlways,
    /// Aceita a imagem e nunca responde.
    Silent,
    /// Para de funcionar no terceiro quadro.
    Dies,
}

#[implement(IMFTransform, IMFMediaEventGenerator, ICodecAPI, IMFShutdown)]
struct Card {
    kind: Kind,
    inner: Agile<IMFTransform>,
    knobs: Agile<ICodecAPI>,
    about: Agile<IMFAttributes>,
    events: Agile<IMFMediaEventQueue>,
    ready: Mutex<VecDeque<Agile<IMFSample>>>,
    seen: Mutex<u32>,
    rates: Arc<Mutex<Vec<u32>>>,
    media: Media,
}

fn card(kind: Kind) -> IMFTransform {
    observed_card(kind, Arc::default())
}

fn observed_card(kind: Kind, rates: Arc<Mutex<Vec<u32>>>) -> IMFTransform {
    let media = Media::open().expect("Media Foundation");
    let inner = system_encoder().expect("codificador");
    // SAFETY: só cria objetos e escreve valores neles.
    let (about, events) = unsafe {
        let mut about = None;
        MFCreateAttributes(&mut about, 3).expect("atributos");
        let about = about.expect("atributos");
        let textures = u32::from(kind != Kind::PlainMemory);
        about.SetUINT32(&MF_TRANSFORM_ASYNC, 1).expect("atributo");
        about
            .SetUINT32(&MF_SA_D3D11_AWARE, textures)
            .expect("atributo");
        (about, MFCreateEventQueue().expect("avisos"))
    };
    Card {
        kind,
        knobs: Agile(inner.cast().expect("ajustes")),
        inner: Agile(inner),
        about: Agile(about),
        events: Agile(events),
        ready: Mutex::default(),
        seen: Mutex::default(),
        rates,
        media,
    }
    .into()
}

impl Card {
    fn say(&self, what: MF_EVENT_TYPE) -> Result<()> {
        // SAFETY: o aviso vai sem valor.
        unsafe {
            self.events.0.QueueEventParamVar(
                what.0 as u32,
                &GUID::zeroed(),
                S_OK,
                std::ptr::null::<PROPVARIANT>(),
            )
        }
    }

    /// Uma amostra nova, com bytes de outra mudados por `change`.
    fn changed(
        &self,
        from: &IMFSample,
        change: impl FnOnce(Vec<u8>) -> Vec<u8>,
    ) -> Result<IMFSample> {
        // SAFETY: só lê uma amostra e escreve em outra.
        unsafe {
            let bytes = change(read(&from.ConvertToContiguousBuffer()?, <[u8]>::to_vec)?);
            let new = self.media.sample()?;
            new.AddBuffer(&self.media.filled(&bytes)?)?;
            new.SetSampleTime(from.GetSampleTime()?)?;
            new.SetSampleDuration(from.GetSampleDuration()?)?;
            Ok(new)
        }
    }

    fn press(&self, sample: &IMFSample) -> Result<IMFSample> {
        // SAFETY: só chamadas ao codificador de dentro, com objetos vivos.
        unsafe {
            if self.kind == Kind::KeysAlways {
                let key = VARIANT::from(1_u32);
                self.knobs
                    .0
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &key)?;
            }
            let area = (SIZE.0 * SIZE.1) as usize;
            let sample = match self.kind {
                Kind::SwapsColors => self.changed(sample, |mut bytes| {
                    let (pairs, _) = bytes[area..].as_chunks_mut::<2>();
                    pairs.iter_mut().for_each(|pair| pair.swap(0, 1));
                    bytes
                })?,
                _ => sample.clone(),
            };
            self.inner.0.ProcessInput(0, &sample, 0)?;
            let length = self.inner.0.GetOutputStreamInfo(0)?.cbSize;
            let place = self.media.sample()?;
            place.AddBuffer(&self.media.memory(length)?)?;
            let out = take(&self.inner.0, Some(place))?;
            match self.kind {
                Kind::HeaderAside => self.changed(&out, |bytes| {
                    let rest = annexb::units(&bytes).filter(|unit| !matches!(unit[0] & 31, 7 | 8));
                    rest.flat_map(|unit| [&[0, 0, 0, 1], unit].concat())
                        .collect()
                }),
                _ => Ok(out),
            }
        }
    }
}

impl IMFTransform_Impl for Card_Impl {
    fn GetStreamLimits(&self, a: *mut u32, b: *mut u32, c: *mut u32, d: *mut u32) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetStreamLimits(a, b, c, d) }
    }

    fn GetStreamCount(&self, inputs: *mut u32, outputs: *mut u32) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetStreamCount(inputs, outputs) }
    }

    fn GetStreamIDs(&self, _: u32, _: *mut u32, _: u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetInputStreamInfo(&self, _: u32, _: *mut MFT_INPUT_STREAM_INFO) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetOutputStreamInfo(&self, _: u32) -> Result<MFT_OUTPUT_STREAM_INFO> {
        Ok(MFT_OUTPUT_STREAM_INFO {
            dwFlags: MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32,
            ..Default::default()
        })
    }

    fn GetAttributes(&self) -> Result<IMFAttributes> {
        Ok(self.about.0.clone())
    }

    fn GetInputStreamAttributes(&self, _: u32) -> Result<IMFAttributes> {
        Err(E_NOTIMPL.into())
    }

    fn GetOutputStreamAttributes(&self, _: u32) -> Result<IMFAttributes> {
        Err(E_NOTIMPL.into())
    }

    fn DeleteInputStream(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn AddInputStreams(&self, _: u32, _: *const u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetInputAvailableType(&self, stream: u32, index: u32) -> Result<IMFMediaType> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetInputAvailableType(stream, index) }
    }

    fn GetOutputAvailableType(&self, stream: u32, index: u32) -> Result<IMFMediaType> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetOutputAvailableType(stream, index) }
    }

    fn SetInputType(&self, stream: u32, kind: Ref<IMFMediaType>, flags: u32) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.SetInputType(stream, kind.as_ref(), flags) }
    }

    fn SetOutputType(&self, stream: u32, kind: Ref<IMFMediaType>, flags: u32) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.SetOutputType(stream, kind.as_ref(), flags) }
    }

    fn GetInputCurrentType(&self, stream: u32) -> Result<IMFMediaType> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetInputCurrentType(stream) }
    }

    fn GetOutputCurrentType(&self, stream: u32) -> Result<IMFMediaType> {
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.GetOutputCurrentType(stream) }
    }

    fn GetInputStatus(&self, _: u32) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }

    fn GetOutputStatus(&self) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }

    fn SetOutputBounds(&self, _: i64, _: i64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn ProcessEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn ProcessMessage(&self, message: MFT_MESSAGE_TYPE, value: usize) -> Result<()> {
        if message == MFT_MESSAGE_SET_D3D_MANAGER {
            return Ok(());
        }
        // SAFETY: repassa o que veio.
        unsafe { self.inner.0.ProcessMessage(message, value) }?;
        match message == MFT_MESSAGE_NOTIFY_START_OF_STREAM {
            true => self.say(METransformNeedInput),
            false => Ok(()),
        }
    }

    fn ProcessInput(&self, _: u32, sample: Ref<IMFSample>, _: u32) -> Result<()> {
        let count = {
            let mut seen = self.seen.lock().expect("contagem");
            *seen += 1;
            *seen
        };
        if self.kind == Kind::Silent {
            return Ok(());
        }
        if self.kind == Kind::Dies && count == 3 {
            return self.say(MEError);
        }
        let frame = self.press(sample.ok()?)?;
        self.ready.lock().expect("fila").push_back(Agile(frame));
        if self.kind != Kind::HoldsOne || count > 1 {
            self.say(METransformHaveOutput)?;
        }
        self.say(METransformNeedInput)
    }

    fn ProcessOutput(
        &self,
        _: u32,
        _: u32,
        places: *mut MFT_OUTPUT_DATA_BUFFER,
        _: *mut u32,
    ) -> Result<()> {
        let frame = self.ready.lock().expect("fila").pop_front();
        let frame = frame.ok_or(MF_E_TRANSFORM_NEED_MORE_INPUT)?;
        // SAFETY: quem chama dá um lugar, vazio porque este codificador traz as amostras.
        unsafe { (*places).pSample = ManuallyDrop::new(Some(frame.0)) };
        Ok(())
    }
}

impl IMFMediaEventGenerator_Impl for Card_Impl {
    fn GetEvent(&self, _: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        Err(E_NOTIMPL.into())
    }

    fn BeginGetEvent(&self, to: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.events.0.BeginGetEvent(to.as_ref(), state.as_ref()) }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        // SAFETY: repassa o que veio.
        unsafe { self.events.0.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        what: u32,
        extended: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe {
            self.events
                .0
                .QueueEventParamVar(what, extended, status, value)
        }
    }
}

impl IMFShutdown_Impl for Card_Impl {
    fn Shutdown(&self) -> Result<()> {
        // SAFETY: só encerra a fila de avisos.
        unsafe { self.events.0.Shutdown() }
    }

    fn GetShutdownStatus(&self) -> Result<MFSHUTDOWN_STATUS> {
        Err(E_NOTIMPL.into())
    }
}

impl ICodecAPI_Impl for Card_Impl {
    fn IsSupported(&self, what: *const GUID) -> Result<()> {
        // SAFETY: repassa o que veio.
        unsafe { self.knobs.0.IsSupported(what) }
    }

    fn IsModifiable(&self, _: *const GUID) -> HRESULT {
        E_NOTIMPL
    }

    fn GetParameterRange(
        &self,
        _: *const GUID,
        _: *mut VARIANT,
        _: *mut VARIANT,
        _: *mut VARIANT,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetParameterValues(&self, _: *const GUID, _: *mut *mut VARIANT, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetDefaultValue(&self, _: *const GUID) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }

    fn GetValue(&self, _: *const GUID) -> Result<VARIANT> {
        Err(E_NOTIMPL.into())
    }

    fn SetValue(&self, what: *const GUID, value: *const VARIANT) -> Result<()> {
        // SAFETY: o codificador envia uma chave e uma variante que vivem
        // até o retorno da chamada, inclusive enquanto a placa as consulta.
        unsafe {
            if self.kind == Kind::IgnoresKey && *what == CODECAPI_AVEncVideoForceKeyFrame {
                return Ok(());
            }
            if *what == CODECAPI_AVEncCommonMeanBitRate {
                let rate = u32::try_from(&*value)?;
                self.rates
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(rate);
            }
            self.knobs.0.SetValue(what, value)
        }
    }

    fn RegisterForEvent(&self, _: *const GUID, _: isize) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnregisterForEvent(&self, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllDefaults(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetValueWithNotify(
        &self,
        _: *const GUID,
        _: *const VARIANT,
        _: *mut *mut GUID,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllDefaultsWithNotify(&self, _: *mut *mut GUID, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetAllSettings(&self, _: Ref<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllSettings(&self, _: Ref<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetAllSettingsWithNotify(
        &self,
        _: Ref<IStream>,
        _: *mut *mut GUID,
        _: *mut u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

fn open(gpu: &Gpu, kind: Kind) -> Result<Encoder> {
    Encoder::of_card(gpu, card(kind), SIZE, Quality::FULL)
}

/// A taxa realmente chega à placa, só quando muda. A compressibilidade
/// do conteúdo por si só também pode fazer o quadro seguinte ficar menor.
#[test]
fn a_taxa_chega_a_placa_sem_reabrir() {
    let gpu = Gpu::open().expect("placa");
    let rates = Arc::default();
    let transform = observed_card(Kind::Good, Arc::clone(&rates));
    let encoder = Encoder::of_card(&gpu, transform, SIZE, Quality::FULL).expect("codificador");
    let mut compressor = Compressor::with(encoder);
    let mut wanted = vec![Quality::FULL.bitrate];
    for (n, bitrate) in (1..).zip([Quality::FULL.bitrate, 1_000_000, 1_000_000, 4_000_000]) {
        let image = frame(&gpu, SIZE, n);
        let quality = Quality {
            bitrate,
            ..Quality::FULL
        };
        let (alone, _) = compressor
            .press(&gpu, &image, quality, n == 1)
            .expect("quadro");
        assert_eq!(alone, n == 1);
        if wanted.last() != Some(&bitrate) {
            wanted.push(bitrate);
        }
        assert_eq!(
            *rates.lock().unwrap_or_else(PoisonError::into_inner),
            wanted
        );
    }
}

/// O caminho das placas inteiro, menos a placa: texturas, avisos, cabeçalho ao lado e quadros-chave pedidos.
#[test]
fn um_codificador_por_avisos_serve() {
    let gpu = Gpu::open().expect("placa");
    for kind in [Kind::Good, Kind::PlainMemory, Kind::HeaderAside] {
        let mut encoder = open(&gpu, kind).expect("codificador");
        assert_eq!(encoder.takes_textures(), kind != Kind::PlainMemory);
        encoder
            .prove(&gpu)
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let mut decoder = Decoder::software().expect("decodificador");
        for n in 1..=20 {
            let key = n == 1 || n == 12;
            let (alone, bytes) = encoder
                .press(&gpu, &frame(&gpu, SIZE, n), key)
                .expect("quadro");
            assert_eq!(alone, key, "{kind:?}, quadro {n}");
            assert_eq!(annexb::header(&bytes).is_some(), key);
            let picture = decoder.open(&bytes).expect("vivo").expect("abre na hora");
            assert_eq!(number(&picture), Ok(n), "{kind:?}");
        }
    }
}

#[test]
fn a_prova_recusa_cada_defeito() {
    let gpu = Gpu::open().expect("placa");
    let flaws = [
        Kind::HoldsOne,
        Kind::SwapsColors,
        Kind::IgnoresKey,
        Kind::KeysAlways,
        Kind::Silent,
        Kind::Dies,
    ];
    for flaw in flaws {
        let mut encoder = open(&gpu, flaw).expect("abre como se estivesse bom");
        assert!(encoder.prove(&gpu).is_err(), "{flaw:?} passou");
    }
    // O primeiro que serve é o escolhido.
    let candidates = [Kind::SwapsColors, Kind::Dies, Kind::Good, Kind::Good];
    let mut tried = 0;
    let chosen = Encoder::first_good(
        &gpu,
        candidates.into_iter().map(|kind| {
            tried += 1;
            open(&gpu, kind)
        }),
    );
    assert!(chosen.is_some());
    assert_eq!(tried, 3);
    let none = Encoder::first_good(
        &gpu,
        [Err(E_FAIL.into()), open(&gpu, Kind::Dies)].into_iter(),
    );
    assert!(none.is_none(), "sem nenhum bom, fica o do processador");
}

/// A prova da placa deixa quadros de referência no codificador. Ao entrar
/// em uso, ele deve abrir uma sequência nova mesmo sem um pedido do visor.
#[test]
fn o_primeiro_quadro_depois_da_prova_e_independente() {
    let gpu = Gpu::open().expect("placa");
    let mut compressor = Compressor::default();
    let mut decoder = Decoder::software().expect("decodificador");
    for n in 1..=2 {
        let image = frame(&gpu, SIZE, n);
        let (alone, bytes) = compressor
            .press_with(&gpu, &image, Quality::FULL, false, |_, gpu, _, _| {
                assert_eq!(n, 1, "o codificador continua entre os dois quadros");
                let mut encoder = open(gpu, Kind::Good)?;
                encoder.prove(gpu)?;
                Ok(encoder)
            })
            .expect("quadro");
        assert_eq!(alone, n == 1);
        let picture = decoder.open(&bytes).expect("vivo").expect("abre na hora");
        assert_eq!(number(&picture), Ok(n));
    }
}

/// O da placa para no meio: o do processador continua, sem perder nem a imagem em que ele parou.
#[test]
fn a_placa_que_para_da_lugar_ao_processador() {
    let gpu = Gpu::open().expect("placa");
    let mut compressor = Compressor::with(open(&gpu, Kind::Dies).expect("codificador"));
    let mut decoder = Decoder::software().expect("decodificador");
    for n in 1..=6 {
        let image = frame(&gpu, SIZE, n);
        let frame = compressor.press(&gpu, &image, Quality::FULL, n == 1);
        let (alone, bytes) = frame.expect("quadro");
        assert_eq!(alone, n == 1 || n == 3, "quadro {n}");
        let picture = decoder.open(&bytes).expect("vivo").expect("abre na hora");
        assert_eq!(number(&picture), Ok(n));
    }
}

/// Um codificador descartado não deixa ninguém escutando.
#[test]
fn descartar_solta_tudo() {
    let gpu = Gpu::open().expect("placa");
    for kind in [Kind::Good, Kind::Silent] {
        let transform = card(kind);
        let mut encoder =
            Encoder::of_card(&gpu, transform.clone(), SIZE, Quality::FULL).expect("codificador");
        let _ = encoder.press(&gpu, &frame(&gpu, SIZE, 1), true);
        drop(encoder);
        // Sobra a nossa, depois que a thread do sistema larga o último aviso.
        eventually("última referência", || references(&transform) == 1);
    }
}

fn references(object: &IMFTransform) -> u32 {
    let raw = object.as_raw();
    // SAFETY: soma e desconta uma referência, em um objeto vivo.
    unsafe {
        let table = *raw.cast::<*const windows::core::IUnknown_Vtbl>();
        ((*table).AddRef)(raw);
        ((*table).Release)(raw)
    }
}
