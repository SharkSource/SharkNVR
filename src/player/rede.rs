//! O vídeo e o som da câmera por RTSP, sempre em TCP: em Wi-Fi, com UDP a imagem se desmancha.

use super::{Codec, Pacote, SEGUNDO, Tempo, Trilha};
use crate::onvif::Acesso;
use futures::StreamExt;
use retina::client::{
    Credentials, InitialTimestampPolicy, PlayOptions, Session, SessionGroup, SessionOptions, SetupOptions,
    TcpTransportOptions, Transport,
};
use retina::codec::{CodecItem, FrameFormat, ParametersRef};
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

const PRAZO: Duration = Duration::from_secs(10);
/// AAC sem ADTS, como o decodificador do Windows e o MKV querem; o resto como em `SIMPLE`.
const FORMATO: FrameFormat = FrameFormat {
    aac_framing: FrameFormat::MP4.aac_framing,
    ..FrameFormat::SIMPLE
};

#[derive(Debug, PartialEq, Eq)]
pub enum Fim {
    Senha,
    Caiu(String),
}

impl From<retina::Error> for Fim {
    fn from(e: retina::Error) -> Self {
        match e.status_code() {
            Some(401) => Self::Senha,
            Some(404) => Self::Caiu("a câmera não tem este vídeo".into()),
            Some(n) => Self::Caiu(format!("a câmera respondeu com o erro {n}")),
            None => Self::Caiu(motivo(&e.to_string())),
        }
    }
}

/// A biblioteca só mostra o texto do erro, em inglês, com o código do Windows no fim da primeira linha.
fn motivo(texto: &str) -> String {
    let t = texto.lines().next().unwrap_or_default();
    let codigo = t
        .rsplit_once("(os error ")
        .and_then(|x| x.1.trim_end_matches(')').parse().ok());
    if let Some(n) = codigo {
        return crate::em_palavras(&io::Error::from_raw_os_error(n)).into();
    }
    if t == "Timeout" {
        return "tempo esgotado".into();
    }
    if ["Unable to connect", "Error reading", "Error writing"]
        .iter()
        .any(|c| t.starts_with(c))
    {
        return "a conexão caiu".into();
    }
    format!("o vídeo chegou com defeito: {t}")
}

impl From<tokio::time::error::Elapsed> for Fim {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        Self::Caiu("tempo esgotado".into())
    }
}

/// Segue até a conexão acabar, que é sempre um motivo para sair.
pub async fn receber(acesso: &Acesso, alta: bool, grupo: &Arc<SessionGroup>, saida: impl Fn(Arc<Pacote>)) -> Fim {
    match tentar(acesso, alta, grupo, saida).await {
        Ok(()) => Fim::Caiu("a câmera encerrou a transmissão".into()),
        Err(f) => f,
    }
}

async fn tentar(
    acesso: &Acesso,
    alta: bool,
    grupo: &Arc<SessionGroup>,
    saida: impl Fn(Arc<Pacote>),
) -> Result<(), Fim> {
    let numero = if alta { 1 } else { 2 };
    let url = format!("rtsp://{}:{}/stream{numero}", acesso.host, acesso.porta_rtsp);
    let url = url::Url::parse(&url).map_err(|_| Fim::Caiu("endereço inválido".into()))?;
    let opcoes = SessionOptions::default()
        .creds(Some(Credentials {
            username: acesso.usuario.clone(),
            password: acesso.senha.clone(),
        }))
        .user_agent("SharkNVR".into())
        .session_group(Arc::clone(grupo));
    let mut s = timeout(PRAZO, Session::describe(url, opcoes)).await??;

    let codec = |i: usize, s: &Session<_>| {
        let t = &s.streams()[i];
        Some(match (t.media(), t.encoding_name()) {
            ("video", "h264") => (Codec::H264, None),
            ("video", "h265") => (Codec::Hevc, None),
            ("audio", "pcma") => (Codec::Pcm, Some(lei_a as fn(u8) -> i16)),
            ("audio", "pcmu") => (Codec::Pcm, Some(lei_mu as fn(u8) -> i16)),
            ("audio", "mpeg4-generic") => (Codec::Aac, None),
            _ => return None,
        })
    };
    let n = s.streams().len();
    let codecs: Vec<_> = (0..n).map(|i| codec(i, &s)).collect();
    let primeiro = |video: bool| codecs.iter().position(|c| c.is_some_and(|c| c.0.eh_video() == video));
    let video = primeiro(true).ok_or_else(|| Fim::Caiu("a câmera não ofereceu vídeo".into()))?;
    let som = primeiro(false);
    for i in [Some(video), som].into_iter().flatten() {
        let opcoes = SetupOptions::default()
            .transport(Transport::Tcp(TcpTransportOptions::default()))
            .frame_format(FORMATO);
        timeout(PRAZO, s.setup(i, opcoes)).await??;
    }
    let opcoes = PlayOptions::default().initial_timestamp(InitialTimestampPolicy::Permissive);
    let mut s = timeout(PRAZO, s.play(opcoes)).await??.demuxed()?;

    let nova = |i: usize, codec: Codec| Trilha {
        id: i as u32,
        codec,
        config: Vec::new(),
        largura: 0,
        altura: 0,
        taxa: 0,
        canais: 0,
    };
    let da_imagem = Arc::new(nova(video, codecs[video].map_or(Codec::H264, |c| c.0)));
    let mut do_som: Option<Arc<Trilha>> = None;
    while let Some(item) = timeout(PRAZO, s.next()).await? {
        match item? {
            CodecItem::VideoFrame(q) => saida(Arc::new(Pacote {
                trilha: Arc::clone(&da_imagem),
                pts: tempo(q.timestamp()),
                chave: q.is_random_access_point(),
                dados: q.into_data(),
            })),
            CodecItem::AudioFrame(q) => {
                let i = q.stream_id();
                let Some((codec, lei)) = codecs[i] else { continue };
                if do_som.is_none()
                    && let Some(ParametersRef::Audio(p)) = s.streams()[i].parameters()
                {
                    do_som = Some(Arc::new(Trilha {
                        config: p.extra_data().to_vec(),
                        taxa: p.clock_rate(),
                        canais: u32::from(p.channels().get()),
                        ..nova(i, codec)
                    }));
                }
                let Some(trilha) = &do_som else { continue };
                saida(Arc::new(Pacote {
                    trilha: Arc::clone(trilha),
                    pts: tempo(q.timestamp()),
                    chave: true,
                    dados: match lei {
                        Some(lei) => q.data().iter().flat_map(|&b| lei(b).to_le_bytes()).collect(),
                        None => q.data().to_vec(),
                    },
                }));
            }
            _ => {}
        }
    }
    Ok(())
}

fn tempo(t: retina::Timestamp) -> Tempo {
    (i128::from(t.elapsed()) * i128::from(SEGUNDO) / i128::from(t.clock_rate().get())) as Tempo
}

/// G.711, lei A.
fn lei_a(b: u8) -> i16 {
    let b = b ^ 0x55;
    let (expoente, m) = (b >> 4 & 7, i16::from(b & 15) << 4);
    let v = match expoente {
        0 => m + 8,
        e => (m + 0x108) << (e - 1),
    };
    if b & 0x80 == 0 { -v } else { v }
}

/// G.711, lei µ.
fn lei_mu(b: u8) -> i16 {
    let b = !b;
    let v = (((i16::from(b & 15) << 3) + 0x84) << (b >> 4 & 7)) - 0x84;
    if b & 0x80 == 0 { v } else { -v }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn erros_em_portugues() {
        for (t, certo) in [
            (
                "Unable to connect to RTSP server: Recusada. (os error 10061)",
                "a conexão foi recusada",
            ),
            ("Error reading from RTSP peer: end of file\n\nconn: x", "a conexão caiu"),
            ("Timeout", "tempo esgotado"),
        ] {
            assert_eq!(motivo(t), certo, "{t}");
        }
    }

    #[test]
    fn g711() {
        // Extremos e silêncio, da recomendação da ITU.
        assert_eq!([0xD5, 0x55, 0xAA, 0x2A].map(lei_a), [8, -8, 32256, -32256]);
        assert_eq!([0xFF, 0x7F, 0x80, 0x00].map(lei_mu), [0, 0, 32124, -32124]);
    }
}
