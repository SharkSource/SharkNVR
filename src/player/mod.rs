//! Vídeo ao vivo: recebe da câmera, decodifica na GPU, mostra, toca o som e grava.

mod audio;
mod decod;
mod disco;
mod gravador;
mod maximo;
mod quadros;
mod realce;
mod rede;
mod sessao;
mod tela;

pub use audio::{Saida, saidas};
pub use disco::Opcoes;
pub use realce::Realce;
pub use sessao::{Aviso, Fase, Medidas, Sessao};
pub use tela::Tela;

use std::sync::Arc;

/// Tempo em unidades de 100 ns, as mesmas do Media Foundation.
pub type Tempo = i64;
pub const SEGUNDO: Tempo = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Aac,
    /// 16 bits, com o byte menor primeiro. É no que vira o G.711 das câmeras.
    Pcm,
}

impl Codec {
    pub fn eh_video(self) -> bool {
        matches!(self, Self::H264 | Self::Hevc)
    }

    pub fn eh_som(self) -> bool {
        !self.eh_video()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trilha {
    pub id: u32,
    pub codec: Codec,
    /// O AudioSpecificConfig do AAC. Os cabeçalhos do vídeo vêm em cada quadro-chave.
    pub config: Vec<u8>,
    pub largura: u32,
    pub altura: u32,
    pub taxa: u32,
    pub canais: u32,
}

/// Um quadro comprimido.
#[derive(Clone, Debug)]
pub struct Pacote {
    pub trilha: Arc<Trilha>,
    pub pts: Tempo,
    pub chave: bool,
    pub dados: Vec<u8>,
}
