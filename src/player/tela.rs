//! Desenha os quadros em uma swapchain para o WinUI: com o processador de vídeo da GPU, com os filtros do realce, ou
//! só com eles quando não há placa que trate vídeo.
//!
//! Os blocos `unsafe` são chamadas a objetos COM do Windows, que o próprio Rust segura enquanto são
//! usados: os ponteiros passados apontam para variáveis locais, vivas até a chamada voltar. O que
//! foge disto está explicado no lugar.

use super::Tempo;
use super::realce::{Esforco, Pintor, Realce};
use crate::trancar;
use std::mem::ManuallyDrop;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::{E_NOINTERFACE, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, IMFSample, MFCreateDXGIDeviceManager};
use windows_core::{Error, IUnknown, Interface, Result};

/// Como o decodificador descreve a imagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Formato {
    pub largura: u32,
    pub altura: u32,
    pub recorte: RECT,
    pub proporcao: (u32, u32),
    pub dxgi: DXGI_FORMAT,
    pub cor: DXGI_COLOR_SPACE_TYPE,
}

pub struct Quadro {
    pub pts: Tempo,
    pub imagem: Imagem,
    pub formato: Formato,
    pub campos: D3D11_VIDEO_FRAME_FORMAT,
}

pub enum Imagem {
    /// Para o processador de vídeo.
    Textura {
        textura: ID3D11Texture2D,
        indice: u32,
        /// Segura a textura: sem isto o decodificador a reaproveita antes da hora.
        _amostra: Option<IMFSample>,
    },
    /// Para os filtros, quando não há processador de vídeo.
    Planos(Planos),
}

/// A luz e as cores em separado.
pub struct Planos {
    pub luz: ID3D11ShaderResourceView,
    pub cor: ID3D11ShaderResourceView,
}

pub struct Grafico {
    pub dispositivo: ID3D11Device,
    pub contexto: ID3D11DeviceContext,
    /// Falta sem placa de vídeo, em máquina virtual e em acesso remoto.
    video: Option<PlacaDeVideo>,
}

struct PlacaDeVideo {
    dispositivo: ID3D11VideoDevice,
    contexto: ID3D11VideoContext1,
    gerente: IMFDXGIDeviceManager,
}

impl Grafico {
    /// Do melhor para o que sempre há: a placa com vídeo, a placa sem ele, e o próprio processador do PC.
    fn novo(so_programa: bool) -> Result<Self> {
        let da_placa = |marcas| Self::de(D3D_DRIVER_TYPE_HARDWARE, marcas);
        let sem_video = D3D11_CREATE_DEVICE_FLAG(0);
        if so_programa {
            return Self::de(D3D_DRIVER_TYPE_WARP, sem_video);
        }
        da_placa(D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| da_placa(sem_video))
            .or_else(|_| Self::de(D3D_DRIVER_TYPE_WARP, sem_video))
    }

    fn de(tipo: D3D_DRIVER_TYPE, marcas: D3D11_CREATE_DEVICE_FLAG) -> Result<Self> {
        let (mut dispositivo, mut contexto) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                tipo,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | marcas,
                Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut dispositivo),
                None,
                Some(&mut contexto),
            )?;
            let (dispositivo, contexto) = (dispositivo.unwrap(), contexto.unwrap());
            _ = contexto.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            Ok(Self {
                video: PlacaDeVideo::nova(&dispositivo, &contexto).ok(),
                dispositivo,
                contexto,
            })
        }
    }

    /// Para o decodificador usar a placa.
    pub fn gerente(&self) -> Option<&IMFDXGIDeviceManager> {
        self.video.as_ref().map(|v| &v.gerente)
    }

    /// Leva para a placa um quadro que está na memória: `inicio` aponta para a luz, em linhas de `passo` bytes, seguida da cor, na metade das linhas.
    pub unsafe fn levar(&self, f: &Formato, inicio: *const u8, passo: u32) -> Result<Imagem> {
        let nova = |largura, altura, formato, uso: D3D11_BIND_FLAG, inicio: *const u8| {
            let mut t = None;
            unsafe {
                self.dispositivo.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: largura,
                        Height: altura,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: formato,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: uso.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut t),
                )?;
                let t: ID3D11Texture2D = t.unwrap();
                self.contexto.UpdateSubresource(&t, 0, None, inicio.cast(), passo, 0);
                Ok::<_, Error>(t)
            }
        };
        if self.video.is_some() {
            return Ok(Imagem::Textura {
                textura: nova(f.largura, f.altura, f.dxgi, D3D11_BIND_DECODER, inicio)?,
                indice: 0,
                _amostra: None,
            });
        }
        let (luz, cor) = if f.dxgi == DXGI_FORMAT_P010 {
            (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM)
        } else {
            (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM)
        };
        let plano = |largura, altura, formato, inicio| {
            let t = nova(largura, altura, formato, D3D11_BIND_SHADER_RESOURCE, inicio)?;
            let mut v = None;
            unsafe { self.dispositivo.CreateShaderResourceView(&t, None, Some(&mut v))? };
            Ok::<_, Error>(v.unwrap())
        };
        // SAFETY: a cor começa logo depois da última linha da luz, dentro do mesmo bloco.
        let da_cor = unsafe { inicio.add(passo as usize * f.altura as usize) };
        Ok(Imagem::Planos(Planos {
            luz: plano(f.largura, f.altura, luz, inicio)?,
            cor: plano(f.largura / 2, f.altura / 2, cor, da_cor)?,
        }))
    }

    fn alvo(&self, t: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
        let mut v = None;
        unsafe { self.dispositivo.CreateRenderTargetView(t, None, Some(&mut v))? };
        Ok(v.unwrap())
    }
}

impl PlacaDeVideo {
    fn nova(d: &ID3D11Device, c: &ID3D11DeviceContext) -> Result<Self> {
        let dispositivo = d.cast()?;
        let (mut senha, mut gerente) = (0, None);
        unsafe {
            MFCreateDXGIDeviceManager(&mut senha, &mut gerente)?;
            let gerente: IMFDXGIDeviceManager = gerente.unwrap();
            gerente.ResetDevice(d, senha)?;
            Ok(Self {
                dispositivo,
                contexto: c.cast()?,
                gerente,
            })
        }
    }
}

/// Leva o quadro para uma textura, com tamanho e cores certos.
struct Processador {
    /// Muda quando a textura de saída é outra.
    saida: ID3D11VideoProcessorOutputView,
    enumerador: ID3D11VideoProcessorEnumerator,
    processador: ID3D11VideoProcessor,
    entrada: Entrada,
    /// Parte da imagem e lugar dela na tela.
    lugar: (RECT, RECT),
}

/// Formato e entrelaçamento.
type Entrada = (Formato, D3D11_VIDEO_FRAME_FORMAT);

/// O quanto a imagem está ampliada, e que ponto dela (de 0 a 1) fica no centro da tela.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Zoom {
    vezes: f64,
    centro: (f64, f64),
}

impl Zoom {
    const NENHUM: Self = Self {
        vezes: 1.0,
        centro: (0.5, 0.5),
    };
    const MAIOR: f64 = 8.0;
}

struct Superficie {
    corrente: IDXGISwapChain2,
    tamanho: (u32, u32),
    /// Direto para a tela.
    processador: Option<Processador>,
    /// Para os filtros, no tamanho da câmera.
    para_filtros: Option<Processador>,
    pintor: Option<Pintor>,
    /// A placa não aceita os filtros.
    sem_filtros: bool,
    alvo: Option<ID3D11RenderTargetView>,
}

pub struct Tela {
    pub(crate) grafico: Grafico,
    superficie: Mutex<Superficie>,
    /// Tamanho pedido pela janela, em pixels, e escala do monitor.
    pedido: Mutex<((u32, u32), (f32, f32))>,
    preencher: AtomicBool,
    zoom: Mutex<Zoom>,
    realce: Mutex<Realce>,
    folego: AtomicU8,
    /// Do último quadro mostrado.
    formato: Mutex<Option<Formato>>,
    versao: AtomicU32,
}

// SAFETY: o dispositivo está em modo multithread e a swapchain só é usada com o Mutex fechado.
unsafe impl Send for Tela {}
unsafe impl Sync for Tela {}

const BUFFERS: u32 = 2;

impl Tela {
    /// `SHARKNVR_SEM_PLACA` faz o app se comportar como em um PC sem placa de vídeo.
    pub fn nova() -> Result<Self> {
        Self::com(std::env::var_os("SHARKNVR_SEM_PLACA").is_some())
    }

    /// `so_programa`: sem usar a placa de vídeo, mesmo que haja uma.
    pub fn com(so_programa: bool) -> Result<Self> {
        super::decod::iniciar_mf();
        let grafico = Grafico::novo(so_programa)?;
        let corrente = unsafe {
            let dxgi: IDXGIDevice1 = grafico.dispositivo.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let fabrica: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            fabrica.CreateSwapChainForComposition(
                &grafico.dispositivo,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: 16,
                    Height: 16,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: BUFFERS,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    ..Default::default()
                },
                None,
            )?
        };
        Ok(Self {
            grafico,
            superficie: Mutex::new(Superficie {
                corrente: corrente.cast()?,
                tamanho: (16, 16),
                processador: None,
                para_filtros: None,
                pintor: None,
                sem_filtros: false,
                alvo: None,
            }),
            pedido: Mutex::new(((16, 16), (1.0, 1.0))),
            preencher: AtomicBool::new(false),
            zoom: Mutex::new(Zoom::NENHUM),
            realce: Mutex::new(Realce::Desligado),
            folego: AtomicU8::new(0),
            formato: Mutex::new(None),
            versao: AtomicU32::new(0),
        })
    }

    /// Para entregar ao `SwapChainPanel`.
    pub fn corrente(&self) -> IUnknown {
        trancar(&self.superficie).corrente.cast().unwrap()
    }

    pub fn redimensionar(&self, pixels: (u32, u32), escala: (f32, f32)) {
        let novo = ((pixels.0.max(16), pixels.1.max(16)), escala);
        let mut p = trancar(&self.pedido);
        if *p != novo {
            *p = novo;
            self.versao.fetch_add(1, Relaxed);
        }
    }

    /// Corta as sobras para ocupar a tela toda, em vez de deixar faixas pretas.
    pub fn preencher(&self, sim: bool) {
        if self.preencher.swap(sim, Relaxed) != sim {
            self.versao.fetch_add(1, Relaxed);
        }
    }

    pub fn realcar(&self, r: Realce) {
        let mut antes = trancar(&self.realce);
        // Escolher de novo o mesmo vale como pedido para tentar outra vez com tudo.
        if self.folego.swap(0, Relaxed) > 0 || *antes != r {
            *antes = r;
            self.versao.fetch_add(1, Relaxed);
        }
    }

    /// A placa não acompanhava, e o realce ficou menor ou desligou.
    pub fn sem_folego(&self) -> Option<&'static str> {
        let r = *trancar(&self.realce);
        match self.esforco(r) {
            Some(Esforco::Maximo) => None,
            Some(Esforco::Completo) => {
                (r == Realce::Maximo).then_some("no nível Forte, para a imagem não travar neste PC")
            }
            Some(Esforco::Reduzido) => Some("reduzido, para a imagem não travar neste PC"),
            None => Some("desligado, para a imagem não travar neste PC"),
        }
    }

    /// Quanto do nível `r` a placa está aguentando; nada é a imagem sem realce.
    fn esforco(&self, r: Realce) -> Option<Esforco> {
        let v = [Esforco::Maximo, Esforco::Completo, Esforco::Reduzido];
        // Sem placa de vídeo, nem adianta tentar o Máximo.
        let inicio = usize::from(r != Realce::Maximo || self.grafico.video.is_none());
        v.get(inicio + usize::from(self.folego.load(Relaxed))).copied()
    }

    /// Quantos milissegundos a placa leva para realçar um quadro; zero enquanto não mediu.
    pub fn tempo_do_realce(&self) -> f64 {
        trancar(&self.superficie).pintor.as_ref().map_or(0.0, Pintor::tempo)
    }

    /// Quantas vezes a imagem está ampliada.
    pub fn zoom(&self) -> f64 {
        trancar(&self.zoom).vezes
    }

    /// Amplia ou reduz `fator` vezes sem tirar do lugar o ponto da tela em `onde`, de 0 a 1.
    pub fn ampliar(&self, fator: f64, onde: (f64, f64)) {
        let Some(f) = *trancar(&self.formato) else { return };
        let tamanho = trancar(&self.pedido).0;
        let mut z = trancar(&self.zoom);
        let novo = mirar(&f, tamanho, self.preencher.load(Relaxed), *z, fator, onde);
        if *z != novo {
            *z = novo;
            self.versao.fetch_add(1, Relaxed);
        }
    }

    /// Muda a cada novo tamanho, para redesenhar o quadro parado.
    pub(crate) fn versao(&self) -> u32 {
        self.versao.load(Relaxed)
    }

    pub fn apagar(&self) {
        let s = trancar(&self.superficie);
        unsafe {
            let Ok(fundo) = s.corrente.GetBuffer::<ID3D11Texture2D>(0) else {
                return;
            };
            if let Ok(alvo) = self.grafico.alvo(&fundo) {
                self.grafico
                    .contexto
                    .ClearRenderTargetView(&alvo, &[0.0, 0.0, 0.0, 1.0]);
                _ = s.corrente.Present(0, DXGI_PRESENT(0));
            }
        }
    }

    /// `ainda` é conferido com a tela reservada: um canal já fechado não desenha por cima do novo.
    pub(crate) fn mostrar(&self, q: &Quadro, ainda: impl Fn() -> bool) -> Result<()> {
        let mut s = trancar(&self.superficie);
        if !ainda() {
            return Ok(());
        }
        let g = &self.grafico;
        let (tamanho, escala) = *trancar(&self.pedido);
        if s.tamanho != tamanho {
            // Quem ainda segura a tela antiga impede a troca.
            (s.processador, s.alvo) = (None, None);
            unsafe {
                g.contexto.ClearState();
                g.contexto.Flush();
                s.corrente.ResizeBuffers(
                    BUFFERS,
                    tamanho.0,
                    tamanho.1,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
                // O painel mede em pixels lógicos; a imagem já vem em pixels reais.
                s.corrente.SetMatrixTransform(&DXGI_MATRIX_3X2_F {
                    _11: 1.0 / escala.0,
                    _22: 1.0 / escala.1,
                    ..Default::default()
                })?;
            }
            s.tamanho = tamanho;
        }
        *trancar(&self.formato) = Some(q.formato);
        let lugar = encaixar(&q.formato, tamanho, self.preencher.load(Relaxed), *trancar(&self.zoom));
        let realce = *trancar(&self.realce);
        let esforco = self
            .esforco(realce)
            .filter(|_| realce != Realce::Desligado && !s.sem_filtros);
        let feito = esforco.is_some_and(|e| match self.com_filtros(&mut s, q, lugar, (realce, e)) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("realce: {e}");
                (s.sem_filtros, s.pintor, s.para_filtros) = (true, None, None);
                false
            }
        });
        if !feito {
            self.direto(&mut s, q, tamanho, lugar)?;
        }
        unsafe { s.corrente.Present(1, DXGI_PRESENT(0)).ok() }
    }

    /// O alvo e o pintor, criados na primeira vez.
    fn preparar(&self, s: &mut Superficie) -> Result<ID3D11RenderTargetView> {
        let g = &self.grafico;
        if s.pintor.is_none() {
            s.pintor = Some(Pintor::novo(&g.dispositivo, &g.contexto, g.video.is_none())?);
        }
        if s.alvo.is_none() {
            s.alvo = Some(g.alvo(&unsafe { s.corrente.GetBuffer(0)? })?);
        }
        Ok(s.alvo.clone().unwrap())
    }

    fn com_filtros(
        &self,
        s: &mut Superficie,
        q: &Quadro,
        (parte, lugar): (RECT, RECT),
        (r, esforco): (Realce, Esforco),
    ) -> Result<()> {
        let alvo = self.preparar(s)?;
        let Superficie {
            pintor, para_filtros, ..
        } = s;
        let p = pintor.as_mut().unwrap();
        let rec = q.formato.recorte;
        let tamanho = ((rec.right - rec.left) as u32, (rec.bottom - rec.top) as u32);
        p.comecar_medida();
        if !p.ja_fez(q.pts, r, tamanho) {
            let inteira = RECT {
                left: 0,
                top: 0,
                right: tamanho.0 as i32,
                bottom: tamanho.1 as i32,
            };
            let base = p.base(tamanho)?;
            match &q.imagem {
                Imagem::Planos(v) => p.converter(v, &q.formato, (rec, inteira), &base.alvo)?,
                Imagem::Textura { .. } => {
                    self.processar(para_filtros, &base.textura, q, tamanho, (rec, inteira))?;
                }
            }
        }
        let parte = RECT {
            left: parte.left - rec.left,
            top: parte.top - rec.top,
            right: parte.right - rec.left,
            bottom: parte.bottom - rec.top,
        };
        p.pintar(&alvo, &parte, &lugar, r, q.pts, esforco)?;
        if p.terminar_medida(q.pts, esforco) {
            self.folego.fetch_add(1, Relaxed);
        }
        Ok(())
    }

    /// Sem o realce.
    fn direto(&self, s: &mut Superficie, q: &Quadro, tamanho: (u32, u32), lugar: (RECT, RECT)) -> Result<()> {
        match &q.imagem {
            Imagem::Planos(v) => {
                let alvo = self.preparar(s)?;
                s.pintor.as_mut().unwrap().converter(v, &q.formato, lugar, &alvo)
            }
            Imagem::Textura { .. } => {
                let fundo = unsafe { s.corrente.GetBuffer(0)? };
                self.processar(&mut s.processador, &fundo, q, tamanho, lugar)
            }
        }
    }

    /// Passa o quadro pelo processador de vídeo até `para`, que mede `tamanho`; `p` guarda o que serve para o próximo.
    fn processar(
        &self,
        p: &mut Option<Processador>,
        para: &ID3D11Texture2D,
        q: &Quadro,
        tamanho: (u32, u32),
        lugar: (RECT, RECT),
    ) -> Result<()> {
        let entrada = (q.formato, q.campos);
        match p {
            Some(p) if p.entrada == entrada => {
                if p.lugar != lugar {
                    self.enquadrar(&p.processador, lugar);
                    p.lugar = lugar;
                }
            }
            _ => *p = Some(self.processador(para, entrada, tamanho, lugar)?),
        }
        self.desenhar(p.as_ref().unwrap(), q)
    }

    fn desenhar(&self, p: &Processador, q: &Quadro) -> Result<()> {
        let (Some(v), Imagem::Textura { textura, indice, .. }) = (&self.grafico.video, &q.imagem) else {
            return Ok(());
        };
        unsafe {
            let mut vista = None;
            v.dispositivo.CreateVideoProcessorInputView(
                textura,
                &p.enumerador,
                &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: *indice,
                        },
                    },
                },
                Some(&mut vista),
            )?;
            let mut fluxo = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(vista),
                ..Default::default()
            };
            let r = v
                .contexto
                .VideoProcessorBlt(&p.processador, &p.saida, 0, std::slice::from_ref(&fluxo));
            ManuallyDrop::drop(&mut fluxo.pInputSurface);
            r
        }
    }

    fn enquadrar(&self, p: &ID3D11VideoProcessor, (origem, destino): (RECT, RECT)) {
        let Some(PlacaDeVideo { contexto: c, .. }) = &self.grafico.video else {
            return;
        };
        unsafe {
            c.VideoProcessorSetStreamSourceRect(p, 0, true, Some(&origem));
            c.VideoProcessorSetStreamDestRect(p, 0, true, Some(&destino));
        }
    }

    fn processador(
        &self,
        para: &ID3D11Texture2D,
        entrada: Entrada,
        tamanho: (u32, u32),
        lugar: (RECT, RECT),
    ) -> Result<Processador> {
        let v = self.grafico.video.as_ref().ok_or_else(|| Error::from(E_NOINTERFACE))?;
        let (f, campos) = entrada;
        let ritmo = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        unsafe {
            let enumerador = v
                .dispositivo
                .CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: campos,
                    InputFrameRate: ritmo,
                    InputWidth: f.largura,
                    InputHeight: f.altura,
                    OutputFrameRate: ritmo,
                    OutputWidth: tamanho.0,
                    OutputHeight: tamanho.1,
                    Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                })?;
            let mut saida = None;
            v.dispositivo.CreateVideoProcessorOutputView(
                para,
                &enumerador,
                &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                },
                Some(&mut saida),
            )?;
            let p = v.dispositivo.CreateVideoProcessor(&enumerador, 0)?;
            let c = &v.contexto;
            // Sem os "realces" do driver, que gastam GPU e mudam a imagem.
            c.VideoProcessorSetStreamAutoProcessingMode(&p, 0, false);
            c.VideoProcessorSetStreamFrameFormat(&p, 0, campos);
            c.VideoProcessorSetStreamColorSpace1(&p, 0, f.cor);
            c.VideoProcessorSetOutputColorSpace1(&p, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            c.VideoProcessorSetOutputBackgroundColor(
                &p,
                false,
                &D3D11_VIDEO_COLOR {
                    Anonymous: D3D11_VIDEO_COLOR_0 {
                        RGBA: D3D11_VIDEO_COLOR_RGBA {
                            R: 0.0,
                            G: 0.0,
                            B: 0.0,
                            A: 1.0,
                        },
                    },
                },
            );
            self.enquadrar(&p, lugar);
            Ok(Processador {
                saida: saida.unwrap(),
                enumerador,
                processador: p,
                entrada,
                lugar,
            })
        }
    }

    /// O quadro inteiro em BGRA, no tamanho em que a câmera o enviou, sem o zoom nem o realce.
    pub fn revelar(&self, q: &Quadro) -> Result<(u32, u32, Vec<u8>)> {
        let mut s = trancar(&self.superficie);
        let (g, r) = (&self.grafico, q.formato.recorte);
        let tamanho = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let lugar = encaixar(&q.formato, tamanho, false, Zoom::NENHUM);
        unsafe {
            let mut t = None;
            g.dispositivo.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: tamanho.0,
                    Height: tamanho.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut t),
            )?;
            let t = t.unwrap();
            match &q.imagem {
                Imagem::Planos(v) => {
                    self.preparar(&mut s)?;
                    let p = s.pintor.as_mut().unwrap();
                    p.converter(v, &q.formato, lugar, &g.alvo(&t)?)?;
                }
                Imagem::Textura { .. } => self.processar(&mut None, &t, q, tamanho, lugar)?,
            }
            self.ler(&t)
        }
    }

    /// Copia o que está na tela em BGRA; serve para conferir o player sem janela.
    pub fn foto(&self) -> Result<(u32, u32, Vec<u8>)> {
        let s = trancar(&self.superficie);
        // Depois do Present, a imagem mostrada é o buffer 1.
        unsafe { self.ler(&s.corrente.GetBuffer(1)?) }
    }

    /// Os bytes de uma textura de quatro bytes por ponto.
    pub(super) unsafe fn ler(&self, origem: &ID3D11Texture2D) -> Result<(u32, u32, Vec<u8>)> {
        let g = &self.grafico;
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            origem.GetDesc(&mut d);
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copia = None;
            g.dispositivo.CreateTexture2D(&d, None, Some(&mut copia))?;
            let copia = copia.unwrap();
            g.contexto.CopyResource(&copia, origem);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            g.contexto.Map(&copia, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut v = Vec::with_capacity((d.Width * d.Height * 4) as usize);
            for y in 0..d.Height as usize {
                // SAFETY: a textura mapeada tem `Height` linhas de `RowPitch` bytes, até o `Unmap`.
                let linha = (m.pData as *const u8).add(y * m.RowPitch as usize);
                v.extend(std::slice::from_raw_parts(linha, d.Width as usize * 4));
            }
            g.contexto.Unmap(&copia, 0);
            Ok((d.Width, d.Height, v))
        }
    }
}

/// Onde a imagem começa e quanto mede em um dos lados da tela, em pixels, contando o que fica para fora. Maior
/// que a tela, ela nunca deixa faixa preta; menor, fica no meio.
fn estender(tela: u32, imagem: f64, zoom: f64, centro: f64) -> (f64, f64) {
    let (tela, imagem) = (f64::from(tela), imagem * zoom);
    let inicio = if imagem > tela {
        (tela / 2.0 - centro * imagem).clamp(tela - imagem, 0.0)
    } else {
        (tela - imagem) / 2.0
    };
    (inicio, imagem)
}

/// Largura e altura da imagem na tela, sem zoom e sem mudar a proporção: inteira, ou cobrindo tudo.
fn medir(f: &Formato, (l, a): (u32, u32), preencher: bool) -> (f64, f64) {
    let largura = f64::from(f.recorte.right - f.recorte.left) * f64::from(f.proporcao.0) / f64::from(f.proporcao.1);
    let altura = f64::from(f.recorte.bottom - f.recorte.top);
    let (x, y) = (f64::from(l) / largura, f64::from(a) / altura);
    let e = if preencher { x.max(y) } else { x.min(y) };
    (largura * e, altura * e)
}

/// O zoom depois de ampliar `fator` vezes, com o ponto da tela em `onde` parado.
fn mirar(f: &Formato, tamanho: (u32, u32), preencher: bool, z: Zoom, fator: f64, onde: (f64, f64)) -> Zoom {
    let vezes = (z.vezes * fator).clamp(1.0, Zoom::MAIOR);
    // Perto de 1, volta ao normal de vez.
    if vezes < 1.02 {
        return Zoom::NENHUM;
    }
    let (largura, altura) = medir(f, tamanho, preencher);
    let centro = |tela: u32, imagem: f64, centro: f64, onde: f64| {
        let (inicio, medida) = estender(tela, imagem, z.vezes, centro);
        let ponto = onde.clamp(0.0, 1.0) * f64::from(tela);
        let nela = ((ponto - inicio) / medida).clamp(0.0, 1.0);
        let medida = imagem * vezes;
        // O que a borda da imagem não deixar mover também não fica guardado.
        let c = (f64::from(tela) / 2.0 - ponto) / medida + nela;
        let (inicio, _) = estender(tela, imagem, vezes, c);
        (f64::from(tela) / 2.0 - inicio) / medida
    };
    Zoom {
        vezes,
        centro: (
            centro(tamanho.0, largura, z.centro.0, onde.0),
            centro(tamanho.1, altura, z.centro.1, onde.1),
        ),
    }
}

/// Parte da imagem e lugar dela na tela.
fn encaixar(f: &Formato, tamanho: (u32, u32), preencher: bool, z: Zoom) -> (RECT, RECT) {
    let (largura, altura) = medir(f, tamanho, preencher);
    // Para um dos lados: a parte da imagem, em pontos dela, e o lugar na tela.
    let lado = |tela: u32, imagem: f64, centro: f64, de: i32, ate: i32| {
        let (inicio, medida) = estender(tela, imagem, z.vezes, centro);
        let t = tela as i32;
        if medida <= f64::from(tela) {
            let m = medida.round() as i32;
            return (de, ate, (t - m) / 2, (t - m) / 2 + m);
        }
        // Par, por causa das cores a cada dois pontos.
        let ponto = |p: f64| de + ((p / medida * f64::from(ate - de) / 2.0).round() * 2.0) as i32;
        let (a, b) = (ponto(-inicio), ponto(f64::from(tela) - inicio));
        (a, b.min(ate), 0, t)
    };
    let r = f.recorte;
    let x = lado(tamanho.0, largura, z.centro.0, r.left, r.right);
    let y = lado(tamanho.1, altura, z.centro.1, r.top, r.bottom);
    (
        RECT {
            left: x.0,
            top: y.0,
            right: x.1,
            bottom: y.1,
        },
        RECT {
            left: x.2,
            top: y.2,
            right: x.3,
            bottom: y.3,
        },
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    fn formato() -> Formato {
        Formato {
            largura: 1920,
            altura: 1088,
            recorte: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            proporcao: (1, 1),
            dxgi: DXGI_FORMAT_NV12,
            cor: DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        }
    }

    #[test]
    fn zoom_no_ponto() {
        let f = formato();
        let ver = |z, t| {
            let (o, d) = encaixar(&f, t, false, z);
            ((o.left, o.top, o.right, o.bottom), (d.left, d.top, d.right, d.bottom))
        };
        let tela = (1920, 1080);
        let mais = |z, onde| mirar(&f, tela, false, z, 2.0, onde);
        let menos = |z, onde| mirar(&f, tela, false, z, 0.5, onde);
        // No meio, sobra a metade do meio; no canto, o canto.
        let meio = mais(Zoom::NENHUM, (0.5, 0.5));
        assert_eq!(ver(meio, tela), ((480, 270, 1440, 810), (0, 0, 1920, 1080)));
        let canto = mais(Zoom::NENHUM, (0.0, 1.0));
        assert_eq!(ver(canto, tela).0, (0, 540, 960, 1080));
        // O ponto sob o mouse não sai do lugar: 25% da tela já era 25% da imagem.
        assert_eq!(ver(mais(Zoom::NENHUM, (0.25, 0.25)), tela).0, (240, 136, 1200, 676));
        // Reduzir de volta mostra a imagem inteira, de qualquer ponto, e há um limite para ampliar.
        assert_eq!(menos(canto, (0.9, 0.1)), Zoom::NENHUM);
        assert_eq!(menos(Zoom::NENHUM, (0.5, 0.5)), Zoom::NENHUM);
        let muito = (0..9).fold(Zoom::NENHUM, |z, _| mais(z, (1.0, 1.0)));
        assert_eq!(muito.vezes, 8.0);
        assert_eq!(ver(muito, tela).0, (1680, 946, 1920, 1080));
        // Em uma tela alta, a imagem ampliada ocupa primeiro as faixas pretas.
        let z = mirar(&f, (1000, 1000), false, Zoom::NENHUM, 1.5, (0.5, 0.0));
        assert_eq!(ver(z, (1000, 1000)), ((320, 0, 1600, 1080), (0, 78, 1000, 922)));
    }

    #[test]
    fn imagem_encaixada() {
        let mut f = formato();
        let r = encaixar(&f, (1000, 1000), false, Zoom::NENHUM).1;
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 218, 1000, 781));
        let (o, d) = encaixar(&f, (1000, 1000), true, Zoom::NENHUM);
        assert_eq!((o.left, o.top, o.right, o.bottom), (420, 0, 1500, 1080));
        assert_eq!((d.right, d.bottom), (1000, 1000));
        // 720x576 com pixel 16:15 vira 4:3.
        f.recorte.right = 720;
        f.recorte.bottom = 576;
        f.proporcao = (16, 15);
        let r = encaixar(&f, (1920, 1080), false, Zoom::NENHUM).1;
        assert_eq!((r.left, r.right), (240, 1680));
    }

    /// Um quadro de 640 × 360 com `luz(x, y)` e sem cor, ou com a cor `cor`.
    fn quadro(t: &Tela, pts: Tempo, cor: (u8, u8), luz: impl Fn(usize, usize) -> u8) -> Quadro {
        let (l, a) = (640, 360);
        let f = Formato {
            largura: l,
            altura: a,
            recorte: RECT {
                left: 0,
                top: 0,
                right: l as i32,
                bottom: a as i32,
            },
            ..formato()
        };
        let mut v: Vec<u8> = (0..(l * a) as usize)
            .map(|i| luz(i % l as usize, i / l as usize))
            .collect();
        v.extend([cor.0, cor.1].repeat((l * a / 4) as usize));
        Quadro {
            pts,
            // SAFETY: `v` tem a luz e a cor inteiras.
            imagem: unsafe { t.grafico.levar(&f, v.as_ptr(), l) }.unwrap(),
            formato: f,
            campos: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        }
    }

    /// Com a placa e sem ela.
    fn telas() -> [Tela; 2] {
        [false, true].map(|so_programa| {
            let t = Tela::com(so_programa).unwrap();
            t.redimensionar((1280, 720), (1.0, 1.0));
            t
        })
    }

    /// Sem deixar o realce diminuir em um PC lento.
    fn mostrar(t: &Tela, q: &Quadro) {
        t.folego.store(0, Relaxed);
        t.mostrar(q, || true).unwrap();
    }

    fn verde(v: &(u32, u32, Vec<u8>), x: u32, y: u32) -> i32 {
        i32::from(v.2[((y * v.0 + x) * 4 + 1) as usize])
    }

    #[test]
    fn cores_iguais_com_e_sem_placa() {
        for t in telas() {
            // Vermelho em BT.709: a luz e as duas cores.
            let q = quadro(&t, 0, (102, 240), |_, _| 63);
            for r in [Realce::Desligado, Realce::Leve] {
                t.realcar(r);
                mostrar(&t, &q);
                let (_, _, v) = t.foto().unwrap();
                let p = &v[(360 * 1280 + 640) * 4..][..3];
                // Na ordem azul, verde, vermelho; o realce pode clarear um pouco.
                assert!(p[0] < 14 && p[1] < 14 && p[2] > 240, "{r:?}: {p:?}");
            }
            let (l, a, v) = t.revelar(&q).unwrap();
            assert_eq!((l, a), (640, 360));
            assert!(v[2] > 240 && v[0] < 14, "{:?}", &v[..4]);
        }
    }

    #[test]
    fn realce_tira_o_chuvisco_sem_deixar_rastro() {
        // Chuvisco diferente em cada quadro, sobre um cinza que uma barra clara atravessa.
        let grao = |x: usize, y: usize, n: usize| {
            let h = (x * 7919 + y * 104_729 + n * 1_299_709).wrapping_mul(2_654_435_761) >> 13;
            (h % 9) as i32 - 4
        };
        for t in telas() {
            let ver = |r: Realce| {
                t.realcar(r);
                for n in 0..12 {
                    let barra = 100 + n * 20;
                    let q = quadro(&t, n as Tempo * 333_333, (128, 128), |x, y| {
                        let base = if (barra..barra + 40).contains(&x) { 200 } else { 120 };
                        (base + grao(x, y, n)) as u8
                    });
                    mostrar(&t, &q);
                }
                t.foto().unwrap()
            };
            let chuvisco = |v: &(u32, u32, Vec<u8>)| {
                let v: Vec<f64> = (900..1240).step_by(3).map(|x| f64::from(verde(v, x, 300))).collect();
                let m = v.iter().sum::<f64>() / v.len() as f64;
                (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
            };
            let (nada, forte) = (ver(Realce::Desligado), ver(Realce::Forte));
            let (antes, depois) = (chuvisco(&nada), chuvisco(&forte));
            assert!(depois < antes * 0.6, "{antes} → {depois}");
            // Na tela, a barra está em 640; por onde ela passou, não sobra nada.
            let (rastro, limpo) = (verde(&forte, 560, 300), verde(&forte, 1100, 300));
            assert!((rastro - limpo).abs() <= 6, "{rastro} e {limpo}");
            assert!(verde(&forte, 680, 300) - limpo > 60);
        }
    }

    #[test]
    fn realce_clareia_so_o_escuro() {
        for t in telas() {
            // Metade em sombra, com detalhe, e metade clara.
            let q = quadro(&t, 0, (128, 128), |x, _| match x {
                0..320 => 32 + 8 * (x / 8 % 2) as u8,
                _ => 210,
            });
            let ver = |r| {
                t.realcar(r);
                mostrar(&t, &q);
                t.foto().unwrap()
            };
            let (nada, forte) = (ver(Realce::Desligado), ver(Realce::Forte));
            let (a, b) = (verde(&nada, 200, 300), verde(&forte, 200, 300));
            assert!(b > a * 14 / 10, "sombra: {a} → {b}");
            let (a, b) = (verde(&nada, 1100, 300), verde(&forte, 1100, 300));
            assert!((a - b).abs() <= 4, "claro: {a} → {b}");
        }
    }

    #[test]
    fn placa_lenta_reduz_o_realce() {
        let t = Tela::com(true).unwrap();
        // Grande, para o processador do PC não dar conta.
        t.redimensionar((3840, 2160), (1.0, 1.0));
        t.realcar(Realce::Forte);
        let mut n = 0;
        while t.esforco(Realce::Forte).is_some() {
            n += 1;
            assert!(n < 60, "{} ms", t.tempo_do_realce());
            t.mostrar(&quadro(&t, n * 333_333, (128, 128), |x, _| x as u8), || true)
                .unwrap();
        }
        assert!(t.sem_folego().is_some());
        // Continua mostrando, e pedir de novo tenta de novo.
        t.mostrar(&quadro(&t, 0, (128, 128), |_, _| 120), || true).unwrap();
        assert!((110..135).contains(&verde(&t.foto().unwrap(), 1900, 1000)));
        t.realcar(Realce::Forte);
        assert_eq!(t.sem_folego(), None);
    }

    #[test]
    fn maximo_limpa_o_que_se_move() {
        let t = Tela::com(false).unwrap();
        if t.grafico.video.is_none() {
            return;
        }
        let grao = |x: usize, y: usize, n: usize| {
            // Sem repetir de um ponto ou quadro para outro: um padrão pareceria movimento.
            let mut h = ((n << 40) | (y << 20) | x) as u64;
            for m in [0xBF58_476D_1CE4_E5B9, 0x94D0_49BB_1331_11EB] {
                h = (h ^ (h >> 30)).wrapping_mul(m);
            }
            ((h >> 33) % 13) as f64 - 6.0
        };
        // Um fundo parado e um retângulo com textura, que anda 7,5 pontos por quadro.
        let ver = |r: Realce, chuvisco: f64, desde: usize| {
            // Uma tela nova, que não tem o passado da outra.
            let t = Tela::com(false).unwrap();
            t.redimensionar((640, 360), (1.0, 1.0));
            t.realcar(r);
            for n in desde..14 {
                let anda = 7.5 * n as f64;
                let q = quadro(&t, n as Tempo * 333_333, (128, 128), |x, y| {
                    let (u, v) = (x as f64 - 100.0 - anda, y as f64);
                    let desenho = if (0.0..200.0).contains(&u) && (80..280).contains(&y) {
                        130.0 + 30.0 * (u * 0.35).sin() * (v * 0.27).cos() + 20.0 * ((u + v) * 0.11).sin()
                    } else {
                        110.0 + 15.0 * (x as f64 * 0.2).sin()
                    };
                    (desenho + chuvisco * grao(x, y, n)) as u8
                });
                mostrar(&t, &q);
            }
            t.foto().unwrap()
        };
        // Dentro do retângulo, longe da beira.
        let longe = |a: &(u32, u32, Vec<u8>), b: &(u32, u32, Vec<u8>)| {
            let pontos = (100..260).flat_map(|y| (220..370).map(move |x| (x, y)));
            let v: Vec<f64> = pontos
                .map(|(x, y)| f64::from(verde(a, x, y) - verde(b, x, y)).powi(2))
                .collect();
            (v.iter().sum::<f64>() / v.len() as f64).sqrt()
        };
        let [(forte, forte_limpo), (maximo, maximo_limpo)] =
            [Realce::Forte, Realce::Maximo].map(|r| (ver(r, 1.0, 0), ver(r, 0.0, 0)));
        let (antes, depois) = (longe(&forte, &forte_limpo), longe(&maximo, &maximo_limpo));
        println!("chuvisco no que se move: {antes:.2} → {depois:.2}");
        assert!(depois < antes * 0.75, "{antes} → {depois}");
        // Sem chuvisco, seguir o movimento não pode borrar a textura: tem de ficar perto do quadro sozinho.
        let certo = ver(Realce::Forte, 0.0, 13);
        let (forte, maximo) = (longe(&forte_limpo, &certo), longe(&maximo_limpo, &certo));
        println!("longe do certo: {forte:.2} → {maximo:.2}");
        assert!(maximo < forte && maximo < 4.0, "{forte} → {maximo}");
    }

    #[test]
    fn maximo_diminui_aos_poucos() {
        let t = Tela::com(false).unwrap();
        if t.grafico.video.is_none() {
            return;
        }
        t.redimensionar((1280, 720), (1.0, 1.0));
        t.realcar(Realce::Maximo);
        let v = [None, Some("Forte"), Some("reduzido"), Some("desligado")];
        for (n, aviso) in v.into_iter().enumerate() {
            t.folego.store(n as _, Relaxed);
            assert_eq!(t.sem_folego().is_some(), aviso.is_some());
            assert!(aviso.is_none_or(|a| t.sem_folego().unwrap().contains(a)));
            // Em todos, com a rede (a imagem dobra) ou sem ela, a mesma imagem.
            for q in 0..3 {
                let q = quadro(&t, (n * 3 + q) as Tempo * 333_333, (128, 128), |x, _| {
                    if x < 320 { 90 } else { 170 }
                });
                t.mostrar(&q, || true).unwrap();
            }
            let f = t.foto().unwrap();
            let (a, b) = (verde(&f, 300, 300), verde(&f, 1000, 300));
            assert!((85..125).contains(&a) && (165..195).contains(&b), "{n}: {a} e {b}");
        }
    }

    #[test]
    fn maximo_sem_placa_vira_forte() {
        let t = Tela::com(true).unwrap();
        t.realcar(Realce::Maximo);
        assert_eq!(t.esforco(Realce::Maximo), Some(Esforco::Completo));
        assert!(t.sem_folego().unwrap().contains("Forte"));
    }
}
