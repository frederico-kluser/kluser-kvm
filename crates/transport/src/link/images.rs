//! Imagem da tela, de quem respondeu à conexão para quem a propôs.
//!
//! A descrição assinada nunca fala dela: enquanto ninguém mostra a tela, a conexão não tem trilha alguma. Quando
//! as duas pontas combinam um compartilhamento pela via confiável, cada uma cria a trilha dele com o número
//! combinado, sem renegociar nada. Encerrado o compartilhamento, a trilha some, e um pacote atrasado dela não
//! tem mais a quem ser entregue.

use std::time::{Duration, Instant};

use kkvm_media::{Coded, Format};
use str0m::bwe::Bitrate;
use str0m::format::{Codec, FormatParams};
use str0m::media::{Frequency, KeyframeRequestKind, MediaData, MediaKind, MediaTime, Mid, Pt};
use str0m::rtp::Ssrc;
use str0m::stats::PeerStats;
use str0m::{Event, RtcConfig};

use super::{Link, LinkEvent};

/// Quadros completos que esperam por um que falta antes de seguir sem ele.
const HELD_BACK: usize = 8;

/// H.264 High, nível 4.2: até 1080p a 60 quadros por segundo. Só os dois programas leem isto.
const H264: (u8, u32) = (96, 0x64_00_2a);
const VP8: u8 = 98;

/// Quem envia imagem mede o caminho neste intervalo. Quem assiste diz o que recebeu a cada 50 ms.
const MEASURE_EVERY: Duration = Duration::from_millis(25);

/// Pacotes guardados para reenviar o que se perder, por quanto tempo, e a parte da rede que os reenvios podem ocupar.
const RESENDS: (usize, Duration, f32) = (1_024, Duration::from_secs(1), 0.15);

/// Quanto a imagem pode ocupar da rede, em bits por segundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// Suposição até a primeira medição. Os pacotes de imagem saem neste ritmo.
    pub first: u32,
    /// Mais do que isto não é procurado. Procurar é enviar mais por um instante, e a entrada espera na mesma fila.
    pub most: u32,
}

/// O caminho até quem assiste, visto pelos pacotes de imagem. A entrada passa pelas mesmas filas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measure {
    /// Quanto a rede parece aguentar, em bits por segundo.
    pub budget: u32,
    /// Ida e volta do pacote mais novo que se sabe que chegou, se houve notícia desde a última medida.
    pub delay: Option<Duration>,
    /// Fração dos pacotes perdidos no último segundo, em milésimos.
    pub loss: u16,
}

/// Por que uma trilha não foi aberta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackError {
    /// A conexão foi combinada sem imagem, ou é a outra ponta que faz isto.
    NotAllowed,
    /// O número não é maior que o anterior. Repetir um deixaria passar pacotes do compartilhamento antigo, e
    /// repetiria a chave que cifra cada pacote.
    Repeated,
}

/// O que esta ponta faz com imagens.
pub(super) struct Images {
    allowed: bool,
    sends: bool,
    last: u16,
    /// Teto do caminho, em bits por segundo.
    limit: u32,
    track: Option<Track>,
    /// A última ida e volta medida.
    delay: Option<Duration>,
}

struct Track {
    mid: Mid,
    pt: Pt,
    /// O que foi pedido por quem mostra, sem contar o teto do caminho. Quem assiste não tem.
    pace: Option<Pace>,
    start: Instant,
    /// Tempo do último quadro, na unidade do RTP.
    ticks: u64,
    /// Há pacotes do último quadro por sair, e alguém espera por isso.
    full: bool,
}

impl Images {
    pub(super) fn new(allowed: bool, sends: bool) -> Self {
        Self {
            allowed,
            sends,
            last: 0,
            limit: u32::MAX,
            track: None,
            delay: None,
        }
    }

    /// Prepara a pilha para uma trilha que talvez venha a existir.
    pub(super) fn configure(&self, config: RtcConfig) -> RtcConfig {
        let mut config = config.clear_codecs();
        if !self.allowed {
            return config;
        }
        let codecs = config.codec_config();
        let again = |pt: u8| Some(Pt::from(pt + 1));
        codecs.add_h264(H264.0.into(), again(H264.0), true, H264.1);
        codecs.add_config(
            VP8.into(),
            again(VP8),
            Codec::Vp8,
            Frequency::NINETY_KHZ,
            None,
            FormatParams::default(),
        );
        // Só quem envia mede a rede. No outro lado, a pilha acharia que tem algo a enviar.
        config
            .set_reordering_size_video(HELD_BACK)
            .enable_bwe(self.sends.then_some(Bitrate::mbps(1)))
            .set_stats_interval(self.sends.then_some(MEASURE_EVERY))
    }
}

impl Link {
    /// Quem respondeu à conexão abre a trilha de um compartilhamento. Nada sai antes de [`Self::show`].
    pub fn share(
        &mut self,
        now: Instant,
        stream: u16,
        format: Format,
        pace: Pace,
    ) -> Result<(), TrackError> {
        let mid = self.open_track(now, stream, format, Some(pace))?;
        let (ssrc, again) = sources(stream);
        let mut api = self.rtc.direct_api();
        api.declare_media(mid, MediaKind::Video);
        api.declare_stream_tx(ssrc, Some(again), mid, None);
        self.pace(now, pace);
        Ok(())
    }

    /// Teto de uma rota com relay. Preserva o ritmo pedido, inclusive uma pausa, se o caminho mudar.
    pub fn limit_images(&mut self, now: Instant, most: Option<u32>) {
        let limit = most.unwrap_or(u32::MAX);
        if std::mem::replace(&mut self.images.limit, limit) == limit {
            return;
        }
        self.images.delay = None;
        // Medidas da rota antiga não devem reabrir a procura por banda na nova.
        self.events
            .retain(|event| !matches!(event, LinkEvent::Measure(_)));
        if let Some(pace) = self.images.track.as_ref().and_then(|track| track.pace) {
            self.events.push_back(LinkEvent::Measure(Measure {
                budget: pace.first.min(limit),
                loss: 0,
                delay: None,
            }));
            self.pace(now, pace);
        }
    }

    /// Recomeça a medir a rede, sem nada do que se sabia dela. O que ainda não saiu passa a sair no ritmo novo.
    pub fn pace(&mut self, now: Instant, pace: Pace) {
        let Some(request) = self
            .images
            .track
            .as_mut()
            .and_then(|track| track.pace.as_mut())
        else {
            return;
        };
        *request = pace;
        let first = pace.first.min(self.images.limit);
        self.rtc.bwe().reset(Bitrate::bps(first.into()));
        self.seek(now, pace.most);
    }

    /// Deixa a rede se esvaziar: nada do que já saiu é reenviado, e nada mais é procurado. Só faz sentido se o
    /// próximo quadro se decodifica sozinho.
    pub fn hold(&mut self, now: Instant) {
        if let Some(track) = &self.images.track {
            let mut api = self.rtc.direct_api();
            if let Some(stream) = api.stream_tx_by_mid(track.mid, None) {
                let (packets, age, share) = RESENDS;
                stream.set_rtx_cache(packets, age, Some(share));
            }
        }
        self.seek(now, 0);
    }

    /// Muda quanto procurar na rede, sem recomeçar.
    pub fn seek(&mut self, now: Instant, most: u32) {
        let Some(pace) = self
            .images
            .track
            .as_mut()
            .and_then(|track| track.pace.as_mut())
        else {
            return;
        };
        pace.most = most;
        let most = Bitrate::bps(most.min(self.images.limit).into());
        self.rtc.bwe().set_bitrate(Bitrate::ZERO, most);
        self.tick(now);
    }

    /// Quem propôs a conexão passa a aceitar os quadros de um compartilhamento.
    pub fn watch(&mut self, now: Instant, stream: u16, format: Format) -> Result<(), TrackError> {
        let mid = self.open_track(now, stream, format, None)?;
        let (ssrc, again) = sources(stream);
        let mut api = self.rtc.direct_api();
        api.declare_media(mid, MediaKind::Video);
        api.expect_stream_rx(ssrc, Some(again), mid, None);
        api.enable_twcc_feedback();
        self.tick(now);
        Ok(())
    }

    fn open_track(
        &mut self,
        now: Instant,
        stream: u16,
        format: Format,
        pace: Option<Pace>,
    ) -> Result<Mid, TrackError> {
        if !self.images.allowed || self.images.sends != pace.is_some() {
            return Err(TrackError::NotAllowed);
        }
        if stream <= self.images.last {
            return Err(TrackError::Repeated);
        }
        self.close_track(now);
        let mid = Mid::from(format!("v{stream}").as_str());
        self.images.last = stream;
        self.images.track = Some(Track {
            mid,
            pt: match format {
                Format::H264 => H264.0,
                Format::Vp8 => VP8,
            }
            .into(),
            pace,
            start: now,
            ticks: 0,
            full: false,
        });
        Ok(mid)
    }

    /// Fecha a trilha. O que ainda não saiu é descartado, e o que chegar dela também.
    pub fn close_track(&mut self, now: Instant) {
        if let Some(track) = self.images.track.take() {
            self.rtc.direct_api().remove_media(track.mid);
            self.tick(now);
        }
    }

    /// Envia um quadro. Devolve se já cabe outro. Se não couber, [`LinkEvent::Room`] avisa quando couber.
    pub fn show(&mut self, now: Instant, frame: &Coded) -> bool {
        // O relógio da pilha precisa estar em dia para medir a rede.
        self.tick(now);
        let Some(track) = self.images.track.as_mut().filter(|_| self.up) else {
            return true;
        };
        let elapsed = frame.at.saturating_duration_since(track.start);
        let ticks = u64::try_from(elapsed.as_micros() * 9 / 100).unwrap_or(u64::MAX);
        // Dois quadros com o mesmo tempo seriam lidos como um só.
        track.ticks = ticks.max(track.ticks + 1);
        let time = MediaTime::from_90khz(track.ticks);
        if let Some(writer) = self.rtc.writer(track.mid) {
            let _ = writer.write(track.pt, frame.at, time, frame.bytes.clone());
        }
        self.tick(now);
        let full = self.is_sending();
        if let Some(track) = &mut self.images.track {
            track.full = full;
        }
        !full
    }

    /// Tempo do último quadro enviado, como quem assiste o recebe. Zero se nenhum saiu.
    pub fn last_shown(&self) -> u32 {
        self.images.track.as_ref().map_or(0, |t| on_wire(t.ticks))
    }

    /// Se ainda há pacotes de imagem por sair.
    fn is_sending(&mut self) -> bool {
        let Some(track) = &self.images.track else {
            return false;
        };
        let mut api = self.rtc.direct_api();
        let stream = api.stream_tx_by_mid(track.mid, None);
        // Enchimento não conta: só o que é imagem tem hora de chegada na fila.
        let first = stream.and_then(|s| s.queue_info().and_then(|q| q.first_unsent()));
        first.is_some()
    }

    /// Pede a quem mostra um quadro que se decodifique sozinho.
    pub fn refresh(&mut self, now: Instant) {
        if self.images.sends {
            return;
        }
        if let Some(track) = &self.images.track
            && let Some(mut writer) = self.rtc.writer(track.mid)
        {
            let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
            self.tick(now);
        }
    }

    /// Avisa quando o último quadro termina de sair.
    pub(super) fn check_room(&mut self) {
        let waits = self.images.track.as_ref().is_some_and(|t| t.full);
        if !waits || self.is_sending() {
            return;
        }
        if let Some(track) = &mut self.images.track {
            track.full = false;
        }
        self.events.push_back(LinkEvent::Room);
    }

    /// Trata o que a pilha diz da imagem. O que não é do compartilhamento atual é ignorado.
    pub(super) fn handle_image(&mut self, event: Event) {
        let Images {
            track,
            delay,
            limit,
            ..
        } = &mut self.images;
        let Some(track) = track else {
            return;
        };
        let event = match event {
            Event::MediaData(data) if data.mid == track.mid && data.pt == track.pt => {
                received(data)
            }
            Event::KeyframeRequest(request) if request.mid == track.mid => LinkEvent::Refresh,
            // A estimativa que a pilha anuncia por conta própria é a média de três segundos, e uma rede que
            // encolhe precisa de resposta em um décimo disso.
            Event::PeerStats(PeerStats {
                bwe_tx: Some(estimate),
                egress_loss_fraction,
                rtt,
                ..
            }) => LinkEvent::Measure(Measure {
                loss: (egress_loss_fraction.unwrap_or_default() * 1_000.0) as u16,
                budget: u32::try_from(estimate.as_u64())
                    .unwrap_or(u32::MAX)
                    .min(*limit),
                // Sem notícia, a pilha repete a última. Duas medidas de verdade nunca são iguais.
                delay: rtt.filter(|_| std::mem::replace(delay, rtt) != rtt),
            }),
            _ => return,
        };
        self.events.push_back(event);
    }
}

fn received(data: MediaData) -> LinkEvent {
    LinkEvent::Image {
        time: on_wire(data.time.rebase(Frequency::NINETY_KHZ).numer()),
        contiguous: data.contiguous,
        frame: Coded {
            key: data.is_keyframe(),
            at: data.network_time,
            bytes: data.data,
        },
    }
}

/// O tempo de um quadro no cabeçalho RTP, que tem 32 bits.
const fn on_wire(ticks: u64) -> u32 {
    ticks as u32
}

/// Identificadores dos pacotes de um compartilhamento e das repetições deles, diferentes a cada número.
fn sources(stream: u16) -> (Ssrc, Ssrc) {
    let first = 0x4B4B_0000 + u32::from(stream) * 2;
    (first.into(), (first + 1).into())
}
