//! O realce da imagem: menos chuvisco, sombras mais claras e mais nitidez. Só usa o Direct3D comum a todas as
//! placas. Também é quem converte e desenha quando não há processador de vídeo.
//!
//! Os blocos `unsafe` são como os de `tela`.

use super::Tempo;
use super::maximo::Maximo;
use super::tela::{Formato, Planos};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use windows::Win32::Foundation::{E_FAIL, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_core::{Error, PCSTR, Result, s};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Realce {
    Desligado,
    #[default]
    Leve,
    Forte,
    /// Para placas fortes.
    Maximo,
}

/// Quanto dos filtros a placa aguenta.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Esforco {
    Maximo,
    Completo,
    /// Sem tirar o chuvisco, que é o que mais pesa.
    Reduzido,
}

struct Forca {
    /// Quanto do passado fica em cada quadro.
    passado: f32,
    /// Até onde a diferença é chuvisco, e de onde em diante é movimento.
    chuvisco: (f32, f32),
    alisar: f32,
    sombras: f32,
    nitidez: f32,
}

impl Realce {
    fn forca(self) -> Forca {
        let (passado, chuvisco, alisar, sombras, nitidez) = match self {
            Self::Desligado => (0.0, (0.0, 1.0), 0.0, 0.0, 0.0),
            Self::Leve => (0.7, (0.012, 0.04), 0.35, 0.35, 0.6),
            Self::Forte => (0.85, (0.016, 0.055), 0.7, 0.8, 1.0),
            Self::Maximo => (0.88, (0.016, 0.055), 0.7, 0.8, 1.0),
        };
        Forca {
            passado,
            chuvisco,
            alisar,
            sombras,
            nitidez,
        }
    }
}

/// Mais tons que a tela tem, para as contas não deixarem degraus.
pub const FINO: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;

const FILTROS: [PCSTR; 9] = [
    s!("converter"),
    s!("limpar"),
    s!("iluminar"),
    s!("borrar"),
    s!("ampliar"),
    s!("reduzir_deitado"),
    s!("reduzir_em_pe"),
    s!("nitidez"),
    s!("tela"),
];

#[derive(Clone, Copy)]
enum Filtro {
    Converter,
    Limpar,
    Iluminar,
    Borrar,
    Ampliar,
    ReduzirDeitado,
    ReduzirEmPe,
    Nitidez,
}

/// Uma vez só por execução; vale para todas as placas.
fn compilados() -> Result<&'static [Vec<u8>]> {
    static V: OnceLock<Option<Vec<Vec<u8>>>> = OnceLock::new();
    const FONTE: &str = include_str!("realce.hlsl");
    V.get_or_init(|| FILTROS.iter().map(|f| compilar(*f, FONTE).ok()).collect())
        .as_deref()
        .ok_or_else(|| Error::new(E_FAIL, "os filtros da imagem não compilaram"))
}

pub fn compilar(nome: PCSTR, fonte: &str) -> Result<Vec<u8>> {
    let (mut codigo, mut erros) = (None::<ID3DBlob>, None::<ID3DBlob>);
    // SAFETY: a fonte e os dois blocos vivem durante as chamadas, e cada bloco diz o próprio tamanho.
    unsafe {
        let bytes =
            |b: &ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec();
        let alvo = if nome.as_bytes() == b"tela" {
            s!("vs_4_0")
        } else {
            s!("ps_4_0")
        };
        let r = D3DCompile(
            fonte.as_ptr().cast(),
            fonte.len(),
            s!("realce"),
            None,
            None::<&ID3DInclude>,
            nome,
            alvo,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut codigo,
            Some(&mut erros),
        );
        if let (Err(_), Some(e)) = (&r, &erros) {
            eprintln!("realce: {}", String::from_utf8_lossy(&bytes(e)));
        }
        r?;
        codigo.as_ref().map(bytes).ok_or_else(|| Error::from(E_FAIL))
    }
}

/// Uma textura em que se desenha e da qual se lê.
#[derive(Clone)]
pub struct Folha {
    pub textura: ID3D11Texture2D,
    pub alvo: ID3D11RenderTargetView,
    pub vista: ID3D11ShaderResourceView,
    pub tamanho: (u32, u32),
}

impl Folha {
    pub fn nova(d: &ID3D11Device, tamanho: (u32, u32), formato: DXGI_FORMAT) -> Result<Self> {
        let (mut textura, mut alvo, mut vista) = (None, None, None);
        unsafe {
            d.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: tamanho.0,
                    Height: tamanho.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: formato,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                },
                None,
                Some(&mut textura),
            )?;
            let textura = textura.unwrap();
            d.CreateRenderTargetView(&textura, None, Some(&mut alvo))?;
            d.CreateShaderResourceView(&textura, None, Some(&mut vista))?;
            Ok(Self {
                textura,
                alvo: alvo.unwrap(),
                vista: vista.unwrap(),
                tamanho,
            })
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct Dados {
    pub parte: [f32; 4],
    pub lugar: [f32; 4],
    pub medida: [f32; 4],
    pub a: [f32; 4],
    pub b: [f32; 4],
}

/// Um lugar em uma textura: canto e tamanho.
pub type Area = [f32; 4];

pub fn toda((l, a): (u32, u32)) -> Area {
    [0.0, 0.0, l as f32, a as f32]
}

fn area(r: &RECT) -> Area {
    [r.left, r.top, r.right - r.left, r.bottom - r.top].map(|v| v as f32)
}

/// O que todo filtro usa.
pub struct Mesa {
    pub dispositivo: ID3D11Device,
    pub contexto: ID3D11DeviceContext,
    vertices: ID3D11VertexShader,
    dados: ID3D11Buffer,
    liso: ID3D11SamplerState,
}

impl Mesa {
    pub fn nova(d: &ID3D11Device, c: &ID3D11DeviceContext) -> Result<Self> {
        let vertices = compilados()?.last().unwrap();
        unsafe {
            let (mut vs, mut dados, mut liso) = (None, None, None);
            d.CreateVertexShader(vertices, None, Some(&mut vs))?;
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Dados>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut dados),
            )?;
            d.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut liso),
            )?;
            Ok(Self {
                dispositivo: d.clone(),
                contexto: c.clone(),
                vertices: vs.unwrap(),
                dados: dados.unwrap(),
                liso: liso.unwrap(),
            })
        }
    }

    pub fn filtro(&self, codigo: &[u8]) -> Result<ID3D11PixelShader> {
        let mut p = None;
        unsafe { self.dispositivo.CreatePixelShader(codigo, None, Some(&mut p))? };
        Ok(p.unwrap())
    }

    pub fn preparar(&self) {
        let c = &self.contexto;
        unsafe {
            c.ClearState();
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertices, None);
            c.PSSetSamplers(0, Some(&[Some(self.liso.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.dados.clone())]));
        }
    }

    /// O processador de vídeo e a tela não podem achar as texturas presas aqui.
    pub fn soltar(&self) {
        unsafe { self.contexto.ClearState() };
    }

    pub fn passar(
        &self,
        f: &ID3D11PixelShader,
        d: &Dados,
        de: &[&ID3D11ShaderResourceView],
        para: &[&ID3D11RenderTargetView],
    ) {
        let c = &self.contexto;
        let [x, y, largura, altura] = d.lugar;
        unsafe {
            c.UpdateSubresource(&self.dados, 0, None, std::ptr::from_ref(d).cast(), 0, 0);
            // A mesma textura não pode ser lida e escrita: sai de uma ponta antes de entrar na outra.
            c.PSSetShaderResources(0, Some(&[const { None }; 8]));
            let para: Vec<_> = para.iter().map(|v| Some((*v).clone())).collect();
            c.OMSetRenderTargets(Some(&para), None);
            let de: Vec<_> = de.iter().map(|v| Some((*v).clone())).collect();
            c.PSSetShaderResources(0, Some(&de));
            c.PSSetShader(f, None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: x,
                TopLeftY: y,
                Width: largura,
                Height: altura,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            c.Draw(3, 0);
        }
    }
}

pub struct Pintor {
    mesa: Mesa,
    filtros: Vec<ID3D11PixelShader>,
    /// O quadro em RGB, como veio da câmera.
    base: Option<Folha>,
    /// O quadro limpo e o anterior, que se alternam.
    limpos: Option<[Folha; 2]>,
    /// O quadro que está em `limpos[0]`, e com que força foi limpo.
    feito: Option<(Tempo, Realce)>,
    luz: Option<[Folha; 2]>,
    /// Entre reduzir de lado e reduzir em pé.
    deitada: Option<Folha>,
    /// No tamanho da tela, antes da nitidez.
    pronta: Option<Folha>,
    /// Só existe depois que alguém escolhe esse nível.
    maximo: Option<Maximo>,
    /// Esta placa não faz o nível Máximo.
    desistiu: bool,
    relogio: Relogio,
}

/// Quanto a placa leva em cada quadro. Ela responde depois, sem ninguém esperar por ela.
#[derive(Default)]
struct Relogio {
    /// O tempo todo, o começo e o fim.
    perguntas: Option<[ID3D11Query; 3]>,
    estado: Estado,
    /// Quadros lentos menos os rápidos, desde o último zero.
    lentos: i32,
    demais: i32,
    ultimo: Tempo,
    media: f64,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Estado {
    #[default]
    Livre,
    Medindo,
    Esperando,
    /// A placa não sabe medir.
    Nunca,
}

/// O que um quadro pode levar, em milissegundos: a 30 por segundo, sobra a metade para o resto do PC.
const FOLGA: f64 = 16.0;
/// No Máximo, quem escolhe quer gastar mais; ainda cabe entre dois quadros.
const FOLGA_DO_MAXIMO: f64 = 24.0;
/// Quadros lentos, já descontados os rápidos, para concluir que a placa não acompanha.
const DEMAIS: i32 = 30;
/// O mesmo, quando é o processador do PC que faz as contas: não há outro programa a culpar.
const DEMAIS_SEM_PLACA: i32 = 3;

/// O quanto um quadro pesa na conclusão. Um muito lento vale por alguns, para o usuário não esperar com a imagem aos
/// trancos; mas um só não basta, porque pode ser outro programa abrindo.
fn atraso(ms: f64, folga: f64) -> i32 {
    if ms > folga { (ms / folga).min(5.0) as i32 } else { -1 }
}

impl Relogio {
    fn perguntar(d: &ID3D11Device, tipo: D3D11_QUERY) -> Result<ID3D11Query> {
        let mut q = None;
        let desc = D3D11_QUERY_DESC {
            Query: tipo,
            MiscFlags: 0,
        };
        unsafe { d.CreateQuery(&desc, Some(&mut q))? };
        Ok(q.unwrap())
    }

    fn comecar(&mut self, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        if self.estado != Estado::Livre {
            return;
        }
        if self.perguntas.is_none() {
            let v = [
                D3D11_QUERY_TIMESTAMP_DISJOINT,
                D3D11_QUERY_TIMESTAMP,
                D3D11_QUERY_TIMESTAMP,
            ]
            .map(|t| Self::perguntar(d, t).ok());
            let [Some(a), Some(b), Some(f)] = v else {
                self.estado = Estado::Nunca;
                return;
            };
            self.perguntas = Some([a, b, f]);
        }
        let [tudo, comeco, _] = self.perguntas.as_ref().unwrap();
        unsafe {
            c.Begin(tudo);
            c.End(comeco);
        }
        self.estado = Estado::Medindo;
    }

    fn terminar(&mut self, c: &ID3D11DeviceContext) {
        if self.estado == Estado::Medindo {
            let [tudo, _, fim] = self.perguntas.as_ref().unwrap();
            unsafe {
                c.End(fim);
                c.End(tudo);
            }
            self.estado = Estado::Esperando;
        }
    }

    /// Em milissegundos, quando a resposta da última medida chega.
    fn resposta(&mut self, c: &ID3D11DeviceContext) -> Option<f64> {
        if self.estado != Estado::Esperando {
            return None;
        }
        let [tudo, comeco, fim] = self.perguntas.as_ref().unwrap();
        let mut geral = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        let (mut a, mut b) = (u64::MAX, u64::MAX);
        let sem_empurrar = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
        // Sem resposta, `GetData` diz que deu certo e não escreve nada.
        geral.Frequency = 0;
        unsafe {
            _ = c.GetData(
                tudo,
                Some((&raw mut geral).cast()),
                size_of_val(&geral) as u32,
                sem_empurrar,
            );
            _ = c.GetData(comeco, Some((&raw mut a).cast()), 8, sem_empurrar);
            _ = c.GetData(fim, Some((&raw mut b).cast()), 8, sem_empurrar);
        }
        if geral.Frequency == 0 || a == u64::MAX || b == u64::MAX {
            return None;
        }
        self.estado = Estado::Livre;
        (!geral.Disjoint.as_bool() && b >= a).then(|| (b - a) as f64 * 1000.0 / geral.Frequency as f64)
    }
}

/// Refaz a folha se o tamanho mudou.
pub fn garantir<'a>(
    f: &'a mut Option<Folha>,
    d: &ID3D11Device,
    tamanho: (u32, u32),
    formato: DXGI_FORMAT,
) -> Result<&'a Folha> {
    if f.as_ref().is_none_or(|f| f.tamanho != tamanho) {
        *f = Some(Folha::nova(d, tamanho, formato)?);
    }
    Ok(f.as_ref().unwrap())
}

impl Pintor {
    pub fn novo(d: &ID3D11Device, c: &ID3D11DeviceContext, sem_placa: bool) -> Result<Self> {
        let (_, filtros) = compilados()?.split_last().unwrap();
        let mesa = Mesa::nova(d, c)?;
        Ok(Self {
            filtros: filtros.iter().map(|f| mesa.filtro(f)).collect::<Result<_>>()?,
            mesa,
            base: None,
            limpos: None,
            feito: None,
            luz: None,
            deitada: None,
            pronta: None,
            maximo: None,
            desistiu: false,
            relogio: Relogio {
                demais: if sem_placa { DEMAIS_SEM_PLACA } else { DEMAIS },
                ..Default::default()
            },
        })
    }

    /// Onde pôr o quadro em RGB; muda quando o tamanho muda.
    pub fn base(&mut self, tamanho: (u32, u32)) -> Result<Folha> {
        garantir(
            &mut self.base,
            &self.mesa.dispositivo,
            tamanho,
            DXGI_FORMAT_B8G8R8A8_UNORM,
        )
        .cloned()
    }

    pub fn comecar_medida(&mut self) {
        self.relogio.comecar(&self.mesa.dispositivo, &self.mesa.contexto);
    }

    /// Diz se a placa não está acompanhando.
    pub fn terminar_medida(&mut self, pts: Tempo, esforco: Esforco) -> bool {
        self.relogio.terminar(&self.mesa.contexto);
        if std::mem::take(&mut self.desistiu) {
            return true;
        }
        let r = &mut self.relogio;
        let Some(ms) = r.resposta(&self.mesa.contexto) else {
            return false;
        };
        r.media = if r.media == 0.0 { ms } else { r.media * 0.9 + ms * 0.1 };
        // Redesenhar o mesmo quadro ao mudar o tamanho da janela não conta.
        if pts != r.ultimo {
            r.ultimo = pts;
            let folga = if esforco == Esforco::Maximo {
                FOLGA_DO_MAXIMO
            } else {
                FOLGA
            };
            r.lentos = (r.lentos + atraso(ms, folga)).max(0);
        }
        let demais = r.lentos >= r.demais;
        if demais {
            (r.lentos, r.media) = (0, 0.0);
        }
        demais
    }

    /// Quanto a placa leva por quadro, em milissegundos.
    pub fn tempo(&self) -> f64 {
        self.relogio.media
    }

    /// O quadro já foi limpo com esta força, e só precisa ser desenhado de novo.
    pub fn ja_fez(&self, pts: Tempo, r: Realce, tamanho: (u32, u32)) -> bool {
        self.feito == Some((pts, r)) && self.base.as_ref().is_some_and(|b| b.tamanho == tamanho)
    }

    /// Leva uma parte do quadro que veio na memória comum para um lugar de `alvo`.
    pub fn converter(
        &mut self,
        p: &Planos,
        f: &Formato,
        (parte, lugar): (RECT, RECT),
        alvo: &ID3D11RenderTargetView,
    ) -> Result<()> {
        let cheia = [
            DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
            DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
        ]
        .contains(&f.cor);
        let (preto, da_luz, da_cor) = if cheia {
            (0.0, 1.0, 1.0)
        } else {
            (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0)
        };
        let pesos = match f.cor {
            DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601 | DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601 => {
                [1.402, 0.344_14, 0.714_14, 1.772]
            }
            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P2020 | DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020 => {
                [1.4746, 0.164_55, 0.571_35, 1.8814]
            }
            _ => [1.5748, 0.187_32, 0.468_12, 1.8556],
        };
        let d = Dados {
            parte: area(&parte),
            lugar: area(&lugar),
            medida: medida((f.largura, f.altura)),
            a: [preto, da_luz, da_cor, 0.0],
            b: pesos,
        };
        self.mesa.preparar();
        unsafe { self.mesa.contexto.ClearRenderTargetView(alvo, &[0.0, 0.0, 0.0, 1.0]) };
        self.passar(Filtro::Converter, &d, [&p.luz, &p.cor], alvo);
        self.mesa.soltar();
        Ok(())
    }

    /// Desenha a base em `alvo`. `parte` é o que aparece dela, em pontos, e `lugar`, onde.
    pub fn pintar(
        &mut self,
        alvo: &ID3D11RenderTargetView,
        parte: &RECT,
        lugar: &RECT,
        r: Realce,
        pts: Tempo,
        esforco: Esforco,
    ) -> Result<()> {
        let Some(base) = self.base.clone() else { return Ok(()) };
        let (d, f, tamanho) = (self.mesa.dispositivo.clone(), r.forca(), base.tamanho);
        let (mut parte, lugar) = (area(parte), area(lugar));
        let tudo = esforco < Esforco::Reduzido;
        if esforco > Esforco::Maximo {
            self.maximo = None;
        } else if self.maximo.is_none() {
            match Maximo::novo(&self.mesa) {
                Ok(m) => self.maximo = Some(m),
                Err(e) => {
                    eprintln!("realce: {e}");
                    self.desistiu = true;
                }
            }
        }
        self.mesa.preparar();
        unsafe { self.mesa.contexto.ClearRenderTargetView(alvo, &[0.0, 0.0, 0.0, 1.0]) };

        let pequeno = ((tamanho.0 / 16).max(1), (tamanho.1 / 16).max(1));
        let par = |f: &mut Option<[Folha; 2]>, t, formato| -> Result<bool> {
            let refeita = f.as_ref().is_none_or(|f| f[0].tamanho != t);
            if refeita {
                *f = Some([Folha::nova(&d, t, formato)?, Folha::nova(&d, t, formato)?]);
            }
            Ok(refeita)
        };
        if !tudo {
            self.limpos = None;
        } else if par(&mut self.limpos, tamanho, FINO)? {
            self.feito = None;
        }
        if par(&mut self.luz, pequeno, DXGI_FORMAT_R16_FLOAT)? {
            self.feito = None;
        }
        let refazer = self.feito != Some((pts, r));
        if refazer && let Some(l) = &mut self.limpos {
            l.swap(0, 1);
        }
        let (limpos, [clara, meia]) = (self.limpos.clone(), self.luz.clone().unwrap());
        let fonte = limpos.as_ref().map_or(&base, |l| &l[0]);
        if refazer {
            let filtro = Dados {
                parte: toda(tamanho),
                lugar: toda(tamanho),
                medida: medida(tamanho),
                ..Default::default()
            };
            if let Some([novo, velho]) = &limpos {
                // Depois de uma pausa, o quadro anterior é de outra cena.
                let passado = self.feito.is_some_and(|x| (0..super::SEGUNDO).contains(&(pts - x.0)));
                let limpar = Dados {
                    a: [
                        if passado { f.passado } else { 0.0 },
                        f.chuvisco.0,
                        f.chuvisco.1,
                        f.alisar,
                    ],
                    ..filtro
                };
                let anterior = self.feito.filter(|_| passado).map(|x| x.0);
                let seguiu = match &mut self.maximo {
                    Some(m) => m.limpar(&self.mesa, (&base, velho, novo), (pts, anterior), limpar.a)?,
                    None => false,
                };
                if !seguiu {
                    self.passar(Filtro::Limpar, &limpar, [&base.vista, &velho.vista], &novo.alvo);
                }
            }
            let iluminar = Dados {
                lugar: toda(pequeno),
                ..filtro
            };
            self.passar(Filtro::Iluminar, &iluminar, [&fonte.vista, &fonte.vista], &clara.alvo);
            for (de, para, eixo) in [(&clara, &meia, [1.0, 0.0]), (&meia, &clara, [0.0, 1.0])] {
                let borrar = Dados {
                    lugar: toda(pequeno),
                    medida: medida(pequeno),
                    a: [eixo[0], eixo[1], 0.0, 0.0],
                    ..filtro
                };
                self.passar(Filtro::Borrar, &borrar, [&de.vista, &de.vista], &para.alvo);
            }
            self.feito = Some((pts, r));
        }
        let luz = clara.vista;

        let fim = (lugar[2].max(1.0) as u32, lugar[3].max(1.0) as u32);
        let pronta = garantir(&mut self.pronta, &d, fim, FINO)?.clone();
        let m = medida(tamanho);
        // Do lugar na tela para a imagem inteira, de 0 a 1: é como a luz está guardada.
        let (na_luz, altura) = (
            [f.sombras, parte[0] * m[2], parte[2] * m[2], parte[1] * m[3]],
            parte[3] * m[3],
        );
        // A rede só tem o que fazer quando a imagem é aumentada.
        let mut fonte = fonte.clone();
        if parte[2] < lugar[2]
            && parte[3] < lugar[3]
            && let Some(x) = &mut self.maximo
        {
            (fonte, parte) = x.ampliar(&self.mesa, &fonte, parte)?;
        }
        let (tamanho, m) = (fonte.tamanho, medida(fonte.tamanho));
        if parte[2] <= lugar[2] && parte[3] <= lugar[3] {
            let ampliar = Dados {
                parte,
                lugar: toda(fim),
                medida: m,
                a: [0.0, 0.0, 0.0, altura],
                b: na_luz,
            };
            self.passar(Filtro::Ampliar, &ampliar, [&fonte.vista, &luz], &pronta.alvo);
        } else {
            let meio = (fim.0, tamanho.1);
            let deitada = garantir(&mut self.deitada, &d, meio, FINO)?.clone();
            let lado = Dados {
                parte: [parte[0], 0.0, parte[2], tamanho.1 as f32],
                lugar: toda(meio),
                medida: m,
                a: [1.0, 0.0, parte[2] / lugar[2], 0.0],
                ..Default::default()
            };
            self.passar(Filtro::ReduzirDeitado, &lado, [&fonte.vista, &luz], &deitada.alvo);
            let em_pe = Dados {
                parte: [0.0, parte[1], meio.0 as f32, parte[3]],
                lugar: toda(fim),
                medida: medida(meio),
                a: [0.0, 1.0, parte[3] / lugar[3], altura],
                b: na_luz,
            };
            self.passar(Filtro::ReduzirEmPe, &em_pe, [&deitada.vista, &luz], &pronta.alvo);
        }
        let nitidez = Dados {
            parte: toda(fim),
            lugar,
            medida: medida(fim),
            // Com o chuvisco na imagem, a nitidez o aumentaria.
            a: [f.nitidez * if tudo { 1.0 } else { 0.5 }, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        self.passar(Filtro::Nitidez, &nitidez, [&pronta.vista, &pronta.vista], alvo);
        self.mesa.soltar();
        Ok(())
    }

    fn passar(&self, f: Filtro, d: &Dados, de: [&ID3D11ShaderResourceView; 2], para: &ID3D11RenderTargetView) {
        self.mesa.passar(&self.filtros[f as usize], d, &de, &[para]);
    }
}

pub fn medida((l, a): (u32, u32)) -> [f32; 4] {
    let (l, a) = (l as f32, a as f32);
    [l, a, 1.0 / l, 1.0 / a]
}
