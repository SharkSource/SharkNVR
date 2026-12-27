//! Grava os quadros da câmera em MKV, como vieram: nada é decodificado nem recomprimido.

use super::quadros::{self, Medida};
use super::{Codec, Pacote, SEGUNDO, Tempo, Trilha};
use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Espaço no começo do arquivo para o sumário, escrito no fim.
const SUMARIO: usize = 128;
/// Um grupo é gravado de uma vez: se o app cair, perde-se no máximo isto.
const MAXIMO_GRUPO: usize = 8 * 1024 * 1024;
/// As marcas dentro do grupo têm 16 bits, em milésimos de segundo.
const DURA_GRUPO: i64 = 20_000;
/// Quanto esperar pelo som antes de gravar só a imagem.
const ESPERA_SOM: Tempo = 4 * SEGUNDO;
const MAXIMO_ESPERA: usize = 4000;

pub struct Gravador {
    /// Sem extensão.
    base: PathBuf,
    parte: u32,
    aberto: Option<Aberto>,
    /// Quadros que chegaram antes de se conhecer o formato.
    espera: Vec<Arc<Pacote>>,
    /// De todas as partes.
    pub bytes: u64,
    pub dura: Tempo,
    pub caminho: Option<PathBuf>,
}

struct Aberto {
    arquivo: File,
    video: Arc<Trilha>,
    /// Cabeçalhos do vídeo; se mudarem, começa outro arquivo.
    config: Vec<u8>,
    audio: Option<Arc<Trilha>>,
    ultimo_som: Tempo,
    zero: Tempo,
    ultimo: i64,
    grupo: Vec<u8>,
    inicio_grupo: i64,
    grupo_tem_chave: bool,
    indices: Vec<(i64, u64)>,
    pos: u64,
    /// Onde começa o conteúdo do segmento.
    segmento: u64,
    onde_info: u64,
    onde_trilhas: u64,
    onde_duracao: u64,
}

impl Gravador {
    pub fn novo(base: PathBuf) -> Self {
        Self {
            base,
            parte: 1,
            aberto: None,
            espera: Vec::new(),
            bytes: 0,
            dura: 0,
            caminho: None,
        }
    }

    pub fn receber(&mut self, p: &Arc<Pacote>) -> io::Result<()> {
        if let Some(a) = &mut self.aberto {
            if !a.trocou(p) {
                let antes = (a.pos, a.ultimo);
                a.receber(p)?;
                self.bytes += a.pos - antes.0;
                self.dura += (a.ultimo - antes.1).max(0) * (SEGUNDO / 1000);
                return Ok(());
            }
            self.terminar()?;
            self.parte += 1;
        }
        if self.espera.is_empty() && !(p.trilha.codec.eh_video() && p.chave) {
            return Ok(());
        }
        self.espera.push(Arc::clone(p));
        let primeiro = &self.espera[0];
        let tem_som = self.espera.iter().any(|p| p.trilha.codec.eh_som());
        if !tem_som && p.pts - primeiro.pts < ESPERA_SOM && self.espera.len() < MAXIMO_ESPERA {
            return Ok(());
        }
        let espera = std::mem::take(&mut self.espera);
        let nome = if self.parte > 1 {
            format!(" (parte {})", self.parte)
        } else {
            String::new()
        };
        let mut caminho = self.base.clone().into_os_string();
        caminho.push(nome + ".mkv");
        let a = Aberto::criar(Path::new(&caminho), &espera)?;
        self.bytes += a.pos;
        self.caminho.get_or_insert(caminho.into());
        self.aberto = Some(a);
        espera.iter().try_for_each(|p| self.receber(p))
    }

    /// Fecha o arquivo com o índice, para dar para avançar nele.
    pub fn terminar(&mut self) -> io::Result<()> {
        self.aberto.take().map_or(Ok(()), Aberto::terminar)
    }
}

impl Drop for Gravador {
    fn drop(&mut self) {
        _ = self.terminar();
    }
}

fn mesmo_som(a: &Trilha, b: &Trilha) -> bool {
    (a.codec, a.taxa, a.canais, &a.config) == (b.codec, b.taxa, b.canais, &b.config)
}

impl Aberto {
    fn criar(caminho: &Path, espera: &[Arc<Pacote>]) -> io::Result<Self> {
        let chave = &espera[0];
        let video = Arc::clone(&chave.trilha);
        let config = quadros::cabecalhos(video.codec, &chave.dados);
        let audio = espera.iter().map(|p| &p.trilha).find(|t| t.codec.eh_som()).cloned();
        let trilhas = trilhas(&video, &config, audio.as_deref())?;

        if let Some(p) = caminho.parent() {
            fs::create_dir_all(p)?;
        }
        // Nunca por cima de uma gravação que já existe.
        let arquivo = File::options().write(true).create_new(true).open(caminho)?;
        let mut inicio = elemento(
            0x1A45_DFA3,
            &[
                numero(0x4286, 1),
                numero(0x42F7, 1),
                numero(0x42F2, 4),
                numero(0x42F3, 8),
                elemento(0x4282, b"matroska"),
                numero(0x4287, 4),
                numero(0x4285, 2),
            ]
            .concat(),
        );
        inicio.extend([0x18, 0x53, 0x80, 0x67]);
        // Tamanho desconhecido até o fim: se o app cair, o que foi gravado ainda abre.
        inicio.extend([0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        let segmento = inicio.len() as u64;
        inicio.extend(vazio(SUMARIO));
        let onde_info = inicio.len() as u64 - segmento;
        let info = [
            numero(0x2AD7B1, 1_000_000),
            elemento(0x4D80, b"SharkNVR"),
            elemento(0x5741, b"SharkNVR"),
            real(0x4489, 0.0),
        ]
        .concat();
        inicio.extend(elemento(0x1549_A966, &info));
        let onde_duracao = inicio.len() as u64 - 8;
        let onde_trilhas = inicio.len() as u64 - segmento;
        inicio.extend(trilhas);
        let mut a = Self {
            arquivo,
            video,
            config,
            audio,
            ultimo_som: chave.pts,
            zero: chave.pts,
            ultimo: 0,
            grupo: Vec::new(),
            inicio_grupo: 0,
            grupo_tem_chave: false,
            indices: Vec::new(),
            pos: 0,
            segmento,
            onde_info,
            onde_trilhas,
            onde_duracao,
        };
        a.escrever(&inicio)?;
        Ok(a)
    }

    fn escrever(&mut self, b: &[u8]) -> io::Result<()> {
        self.arquivo.write_all(b)?;
        self.pos += b.len() as u64;
        Ok(())
    }

    /// O formato mudou, como quando a qualidade é trocada no app da câmera.
    fn trocou(&self, p: &Pacote) -> bool {
        if p.trilha.codec.eh_video() {
            if p.trilha.codec != self.video.codec {
                return true;
            }
            let c = if p.chave {
                quadros::cabecalhos(p.trilha.codec, &p.dados)
            } else {
                Vec::new()
            };
            return !c.is_empty() && !quadros::mesma_imagem(p.trilha.codec, &c, &self.config);
        }
        self.audio.as_ref().is_some_and(|a| {
            p.trilha.id == a.id && !mesmo_som(a, &p.trilha)
                || p.trilha.id != a.id && p.pts - self.ultimo_som > SEGUNDO && !mesmo_som(a, &p.trilha)
        })
    }

    fn receber(&mut self, p: &Pacote) -> io::Result<()> {
        let video = p.trilha.codec.eh_video();
        if !video {
            let Some(a) = &self.audio else { return Ok(()) };
            if p.trilha.id != a.id {
                if p.pts - self.ultimo_som <= SEGUNDO || !mesmo_som(a, &p.trilha) {
                    return Ok(());
                }
                self.audio = Some(Arc::clone(&p.trilha));
            }
            self.ultimo_som = p.pts;
        }
        let ms = (p.pts - self.zero) / (SEGUNDO / 1000);
        if ms < 0 {
            return Ok(());
        }
        let chave = video && p.chave;
        if chave || self.grupo.len() > MAXIMO_GRUPO || (ms - self.inicio_grupo).abs() > DURA_GRUPO {
            self.fechar_grupo()?;
            self.inicio_grupo = ms;
            self.grupo_tem_chave = chave;
        }
        let com_tamanho = matches!(p.trilha.codec, Codec::H264 | Codec::Hevc);
        let mut bloco = vec![if video { 0x81 } else { 0x82 }];
        bloco.extend(((ms - self.inicio_grupo) as i16).to_be_bytes());
        bloco.push(if chave || !video { 0x80 } else { 0 });
        if com_tamanho {
            for u in quadros::unidades(&p.dados) {
                bloco.extend((u.len() as u32).to_be_bytes());
                bloco.extend(u);
            }
        } else {
            bloco.extend(&p.dados);
        }
        self.grupo.extend(elemento(0xA3, &bloco));
        self.ultimo = self.ultimo.max(ms);
        Ok(())
    }

    fn fechar_grupo(&mut self) -> io::Result<()> {
        if self.grupo.is_empty() {
            return Ok(());
        }
        if self.grupo_tem_chave {
            self.indices.push((self.inicio_grupo, self.pos - self.segmento));
        }
        let mut corpo = numero(0xE7, self.inicio_grupo as u64);
        corpo.append(&mut self.grupo);
        self.escrever(&elemento(0x1F43_B675, &corpo))
    }

    fn terminar(mut self) -> io::Result<()> {
        self.fechar_grupo()?;
        let onde_indice = self.pos - self.segmento;
        let mut pontos = Vec::new();
        for &(ms, onde) in &self.indices {
            let lugar = [numero(0xF7, 1), numero(0xF1, onde)].concat();
            pontos.extend(elemento(
                0xBB,
                &[numero(0xB3, ms as u64), elemento(0xB7, &lugar)].concat(),
            ));
        }
        self.escrever(&elemento(0x1C53_BB6B, &pontos))?;

        let item = |id: u32, onde: u64| {
            let id = id.to_be_bytes();
            elemento(0x4DBB, &[elemento(0x53AB, &id), numero(0x53AC, onde)].concat())
        };
        let mut sumario = elemento(
            0x114D_9B74,
            &[
                item(0x1549_A966, self.onde_info),
                item(0x1654_AE6B, self.onde_trilhas),
                item(0x1C53_BB6B, onde_indice),
            ]
            .concat(),
        );
        sumario.extend(vazio(SUMARIO - sumario.len()));
        let mut por = |onde: u64, b: &[u8]| {
            self.arquivo.seek(SeekFrom::Start(onde))?;
            self.arquivo.write_all(b)
        };
        por(self.segmento, &sumario)?;
        por(self.onde_duracao, &(self.ultimo as f64 + 40.0).to_be_bytes())?;
        let tamanho = (self.pos - self.segmento) | 1 << 56;
        por(self.segmento - 8, &tamanho.to_be_bytes())?;
        self.arquivo.sync_all()
    }
}

fn nome_do_codec(c: Codec) -> &'static str {
    match c {
        Codec::H264 => "V_MPEG4/ISO/AVC",
        Codec::Hevc => "V_MPEGH/ISO/HEVC",
        Codec::Aac => "A_AAC",
        Codec::Pcm => "A_PCM/INT/LIT",
    }
}

fn trilhas(video: &Trilha, config: &[u8], audio: Option<&Trilha>) -> io::Result<Vec<u8>> {
    let nao_da = || io::Error::other("a câmera usa um formato que não dá para gravar");
    let codec = nome_do_codec(video.codec);
    let Medida { largura, altura, .. } = quadros::medida(video.codec, config).ok_or_else(nao_da)?;
    let privado = quadros::privado(video.codec, config).ok_or_else(nao_da)?;
    let comum = |n: u64, tipo: u64, codec: &str| {
        [
            numero(0xD7, n),
            numero(0x73C5, n),
            numero(0x83, tipo),
            numero(0x9C, 0),
            elemento(0x86, codec.as_bytes()),
        ]
        .concat()
    };
    let imagem = [numero(0xB0, largura.into()), numero(0xBA, altura.into())].concat();
    let mut v = elemento(
        0xAE,
        &[comum(1, 1, codec), elemento(0x63A2, &privado), elemento(0xE0, &imagem)].concat(),
    );
    if let Some(a) = audio {
        let mut som = [real(0xB5, a.taxa.into()), numero(0x9F, a.canais.max(1).into())].concat();
        if a.codec == Codec::Pcm {
            som.extend(numero(0x6264, 16));
        }
        let mut t = comum(2, 2, nome_do_codec(a.codec));
        if !a.config.is_empty() {
            t.extend(elemento(0x63A2, &a.config));
        }
        t.extend(elemento(0xE1, &som));
        v.extend(elemento(0xAE, &t));
    }
    Ok(elemento(0x1654_AE6B, &v))
}

/// Elemento EBML: número, tamanho e conteúdo.
fn elemento(id: u32, corpo: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let mut v = Vec::with_capacity(corpo.len() + 12);
    v.extend(&id[id.iter().position(|b| *b != 0).unwrap_or(3)..]);
    v.extend((corpo.len() as u64 | 1 << 56).to_be_bytes());
    v.extend(corpo);
    v
}

fn numero(id: u32, n: u64) -> Vec<u8> {
    let b = n.to_be_bytes();
    elemento(id, &b[b.iter().position(|b| *b != 0).unwrap_or(7)..])
}

fn real(id: u32, n: f64) -> Vec<u8> {
    elemento(id, &n.to_be_bytes())
}

/// Espaço reservado, com o próprio cabeçalho contado em `n`.
fn vazio(n: usize) -> Vec<u8> {
    elemento(0xEC, &vec![0; n - 9])
}
