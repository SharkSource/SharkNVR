//! O nível Máximo do realce: uma rede neural pequena amplia a imagem, e a limpeza do chuvisco segue o que se move.
//! Também só usa o Direct3D comum, mas pede uma placa de vídeo de verdade.
//!
//! Os blocos `unsafe` são como os de `tela`.

use super::Tempo;
use super::realce::{Area, Dados, FINO, Folha, Mesa, compilar, garantir, medida, toda};
use std::sync::OnceLock;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows_core::{Error, PCSTR, Result, s};

const FILTROS: [PCSTR; 10] = [
    s!("rede_entrar"),
    s!("rede_meio"),
    s!("rede_somar"),
    s!("rede_sair"),
    s!("rede_juntar"),
    s!("cinza"),
    s!("encolher"),
    s!("mover_longe"),
    s!("mover_perto"),
    s!("limpar_movendo"),
];

#[derive(Clone, Copy)]
enum Filtro {
    RedeEntrar,
    RedeMeio,
    RedeSomar,
    RedeSair,
    RedeJuntar,
    Cinza,
    Encolher,
    MoverLonge,
    MoverPerto,
    LimparMovendo,
}

/// Canais da rede, e camadas dela entre a entrada e a saída.
const CANAIS: usize = 16;
const MEIO: usize = 5;
/// O que cabe em `Pesos`, no shader.
const PESOS: usize = 580;
/// Pontos a mais em volta do que aparece, para a rede não estranhar a borda.
const MARGEM: f32 = 8.0;

/// Uma vez só por execução.
fn compilados() -> Result<&'static [Vec<u8>]> {
    static V: OnceLock<Option<Vec<Vec<u8>>>> = OnceLock::new();
    const FONTE: &str = concat!(include_str!("realce.hlsl"), include_str!("maximo.hlsl"));
    V.get_or_init(|| {
        std::thread::scope(|s| {
            let v = FILTROS.map(|f| {
                let nome = f.as_ptr() as usize;
                // SAFETY: os nomes são constantes do programa.
                s.spawn(move || compilar(PCSTR(nome as *const u8), FONTE).ok())
            });
            v.into_iter().map(|t| t.join().ok().flatten()).collect()
        })
    })
    .as_deref()
    .ok_or_else(|| Error::new(E_FAIL, "os filtros do nível Máximo não compilaram"))
}

/// Os números da rede, camada por camada: os pesos por saída, entrada, linha e coluna, e o que se soma a cada saída.
fn camadas() -> Vec<(Vec<f32>, Vec<f32>)> {
    let mut v = include_bytes!("maximo.bin")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b));
    let mut tirar = |n: usize| v.by_ref().take(n).collect::<Vec<_>>();
    let mut medidas = vec![(1, CANAIS)];
    medidas.extend([(CANAIS, CANAIS); MEIO]);
    medidas.push((CANAIS, 4));
    medidas
        .into_iter()
        .map(|(entram, saem)| (tirar(9 * entram * saem), tirar(saem)))
        .collect()
}

/// Na ordem em que o shader lê.
fn arrumar(pesos: &[f32], somas: &[f32]) -> Vec<[f32; 4]> {
    let entram = pesos.len() / 9 / somas.len();
    let mut v = Vec::with_capacity(PESOS);
    for quatro in 0..somas.len() / 4 {
        for vizinho in 0..9 {
            for e in 0..entram {
                v.push([0, 1, 2, 3].map(|s| pesos[((quatro * 4 + s) * entram + e) * 9 + vizinho]));
            }
        }
    }
    v.extend_from_slice(somas.as_chunks::<4>().0);
    v.resize(PESOS, [0.0; 4]);
    v
}

pub struct Maximo {
    filtros: Vec<ID3D11PixelShader>,
    pesos: Vec<ID3D11Buffer>,
    /// A saída da primeira camada, e duas que se alternam nas outras.
    canais: Option<[[Folha; 4]; 3]>,
    saida: Option<Folha>,
    dobrada: Option<Folha>,
    /// A luz deste quadro e do anterior, inteira, na metade e em um oitavo do tamanho.
    cinzas: Option<[[Folha; 3]; 2]>,
    /// O quadro que está em `cinzas[0]`.
    de: Option<Tempo>,
    /// De onde veio cada bloco: por alto, melhor, e com a fração do ponto.
    vetores: Option<[Folha; 3]>,
}

impl Maximo {
    pub fn novo(m: &Mesa) -> Result<Self> {
        let filtros = compilados()?.iter().map(|f| m.filtro(f)).collect::<Result<_>>()?;
        let pesos = camadas()
            .iter()
            .map(|(p, s)| {
                let v = arrumar(p, s);
                let mut b = None;
                unsafe {
                    m.dispositivo.CreateBuffer(
                        &D3D11_BUFFER_DESC {
                            ByteWidth: size_of_val(&v[..]) as u32,
                            Usage: D3D11_USAGE_IMMUTABLE,
                            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                            ..Default::default()
                        },
                        Some(&D3D11_SUBRESOURCE_DATA {
                            pSysMem: v.as_ptr().cast(),
                            ..Default::default()
                        }),
                        Some(&mut b),
                    )?;
                }
                Ok(b.unwrap())
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            filtros,
            pesos,
            canais: None,
            saida: None,
            dobrada: None,
            cinzas: None,
            de: None,
            vetores: None,
        })
    }

    fn passar(
        &self,
        m: &Mesa,
        f: Filtro,
        d: &Dados,
        de: &[&ID3D11ShaderResourceView],
        para: &[&ID3D11RenderTargetView],
    ) {
        m.passar(&self.filtros[f as usize], d, de, para);
    }

    /// Limpa `base` em `novo`, usando o quadro limpo anterior, que é o de `anterior`. Diz se deu: no primeiro quadro
    /// ainda não há com o que comparar.
    pub fn limpar(
        &mut self,
        m: &Mesa,
        (base, velho, novo): (&Folha, &Folha, &Folha),
        (pts, anterior): (Tempo, Option<Tempo>),
        a: [f32; 4],
    ) -> Result<bool> {
        let (l, h) = base.tamanho;
        let parte_de = |n: u32| ((l / n).max(1), (h / n).max(1));
        let medidas = [(l, h), parte_de(2), parte_de(8)];
        let d = &m.dispositivo;
        if self.cinzas.as_ref().is_none_or(|c| c[0][0].tamanho != (l, h)) {
            let nova = || -> Result<[Folha; 3]> {
                Ok([
                    Folha::nova(d, medidas[0], DXGI_FORMAT_R8_UNORM)?,
                    Folha::nova(d, medidas[1], DXGI_FORMAT_R16_FLOAT)?,
                    Folha::nova(d, medidas[2], DXGI_FORMAT_R16_FLOAT)?,
                ])
            };
            self.cinzas = Some([nova()?, nova()?]);
            self.de = None;
            let blocos = |n: u32| (l.div_ceil(n), h.div_ceil(n));
            self.vetores = Some([
                Folha::nova(d, blocos(16), DXGI_FORMAT_R16G16_FLOAT)?,
                Folha::nova(d, blocos(8), DXGI_FORMAT_R16G16_FLOAT)?,
                Folha::nova(d, blocos(8), DXGI_FORMAT_R16G16_FLOAT)?,
            ]);
        }
        self.cinzas.as_mut().unwrap().swap(0, 1);
        let [agora, antes] = self.cinzas.clone().unwrap();
        let seguido = anterior.is_some() && self.de == anterior;
        self.de = Some(pts);

        let inteira = Dados {
            parte: toda((l, h)),
            lugar: toda((l, h)),
            medida: medida((l, h)),
            ..Default::default()
        };
        self.passar(m, Filtro::Cinza, &inteira, &[&base.vista], &[&agora[0].alvo]);
        for i in 1..3 {
            let vezes = if i == 1 { 2.0 } else { 4.0 };
            let encolher = Dados {
                parte: toda(medidas[i]).map(|v| v * vezes),
                lugar: toda(medidas[i]),
                medida: medida(medidas[i - 1]),
                ..Default::default()
            };
            self.passar(
                m,
                Filtro::Encolher,
                &encolher,
                &[&agora[i - 1].vista],
                &[&agora[i].alvo],
            );
        }
        if !seguido {
            return Ok(false);
        }
        let [longe, perto, fino] = self.vetores.clone().unwrap();
        let alto = Dados {
            lugar: toda(longe.tamanho),
            medida: medida(medidas[2]),
            ..Default::default()
        };
        self.passar(
            m,
            Filtro::MoverLonge,
            &alto,
            &[&agora[2].vista, &antes[2].vista],
            &[&longe.alvo],
        );
        for (de, para, i, a) in [
            (&longe, &perto, 1, [2.0, 2.0, 2.0, 1.0]),
            (&perto, &fino, 0, [1.0, 1.0, 1.0, 2.0]),
        ] {
            let acertar = Dados {
                lugar: toda(para.tamanho),
                medida: medida(medidas[i]),
                a,
                b: medida(de.tamanho),
                ..Default::default()
            };
            let fontes = [&agora[i].vista, &antes[i].vista, &de.vista];
            self.passar(m, Filtro::MoverPerto, &acertar, &fontes, &[&para.alvo]);
        }
        let limpar = Dados {
            a,
            b: medida(fino.tamanho),
            ..inteira
        };
        let fontes = [&base.vista, &velho.vista, &fino.vista];
        self.passar(m, Filtro::LimparMovendo, &limpar, &fontes, &[&novo.alvo]);
        Ok(true)
    }

    /// Dobra o tamanho do que aparece de `fonte`. Devolve a imagem nova e onde a parte pedida ficou nela.
    pub fn ampliar(&mut self, m: &Mesa, fonte: &Folha, parte: Area) -> Result<(Folha, Area)> {
        let d = &m.dispositivo;
        let lado = |inicio: f32, tamanho: f32, total: u32| {
            let de = (inicio - MARGEM).floor().max(0.0);
            let ate = (inicio + tamanho + MARGEM).ceil().min(total as f32);
            (de, (ate - de).max(1.0) as u32)
        };
        let (x, l) = lado(parte[0], parte[2], fonte.tamanho.0);
        let (y, h) = lado(parte[1], parte[3], fonte.tamanho.1);
        const CANAL: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
        if self.canais.as_ref().is_none_or(|c| c[0][0].tamanho != (l, h)) {
            // As antigas saem antes: as duas podem não caber juntas.
            self.canais = None;
            let nova = || Folha::nova(d, (l, h), CANAL);
            let quatro = || -> Result<[Folha; 4]> { Ok([nova()?, nova()?, nova()?, nova()?]) };
            self.canais = Some([quatro()?, quatro()?, quatro()?]);
        }
        let saida = garantir(&mut self.saida, d, (l, h), CANAL)?.clone();
        let dobrada = garantir(&mut self.dobrada, d, (l * 2, h * 2), FINO)?.clone();
        let canais = self.canais.as_ref().unwrap();
        let por_pesos = |i: usize| unsafe {
            m.contexto.PSSetConstantBuffers(1, Some(&[Some(self.pesos[i].clone())]));
        };
        let da_imagem = Dados {
            lugar: toda((l, h)),
            medida: medida(fonte.tamanho),
            a: [x, y, 0.0, 0.0],
            ..Default::default()
        };
        let dentro = Dados {
            medida: medida((l, h)),
            ..da_imagem
        };
        por_pesos(0);
        let alvos = canais[0].each_ref().map(|f| &f.alvo);
        self.passar(m, Filtro::RedeEntrar, &da_imagem, &[&fonte.vista], &alvos);
        let mut de = 0;
        for i in 1..=MEIO {
            let para = 1 + (i + 1) % 2;
            let mut fontes: Vec<_> = canais[de].iter().map(|f| &f.vista).collect();
            let mut filtro = Filtro::RedeMeio;
            if i == MEIO {
                // A última soma o que saiu da primeira.
                filtro = Filtro::RedeSomar;
                fontes.extend(canais[0].iter().map(|f| &f.vista));
            }
            por_pesos(i);
            self.passar(m, filtro, &dentro, &fontes, &canais[para].each_ref().map(|f| &f.alvo));
            de = para;
        }
        por_pesos(MEIO + 1);
        let fontes = canais[de].each_ref().map(|f| &f.vista);
        self.passar(m, Filtro::RedeSair, &dentro, &fontes, &[&saida.alvo]);
        let juntar = Dados {
            lugar: toda((l * 2, h * 2)),
            ..da_imagem
        };
        self.passar(
            m,
            Filtro::RedeJuntar,
            &juntar,
            &[&fonte.vista, &saida.vista],
            &[&dobrada.alvo],
        );
        let parte = [parte[0] - x, parte[1] - y, parte[2], parte[3]].map(|v| v * 2.0);
        Ok((dobrada, parte))
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::player::Tela;

    /// A mesma rede, feita no processador, para conferir a da placa: `x` tem `l` pontos por linha.
    fn rede_de_conferir(x: &[f32], l: usize) -> Vec<f32> {
        let a = x.len() / l;
        let camada = |x: &[Vec<f32>], (pesos, somas): &(Vec<f32>, Vec<f32>)| -> Vec<Vec<f32>> {
            let ponto = |s: usize, i: usize| {
                let mut r = somas[s];
                for (e, canal) in x.iter().enumerate() {
                    for t in 0..9 {
                        let c = (i % l + t % 3).saturating_sub(1).min(l - 1);
                        let y = (i / l + t / 3).saturating_sub(1).min(a - 1);
                        r += pesos[(s * x.len() + e) * 9 + t] * canal[y * l + c];
                    }
                }
                r
            };
            (0..somas.len())
                .map(|s| (0..l * a).map(|i| ponto(s, i)).collect())
                .collect()
        };
        let v = camadas();
        let primeira = camada(&[x.to_vec()], &v[0]);
        let mut c = primeira.clone();
        for (i, pesos) in v[1..=MEIO].iter().enumerate() {
            c = camada(&c, pesos);
            for (canal, p) in c.iter_mut().zip(&primeira) {
                for (v, p) in canal.iter_mut().zip(p) {
                    *v = if i + 1 == MEIO { *v + p } else { v.max(0.0) };
                }
            }
        }
        let quatro = camada(&c, &v[MEIO + 1]);
        (0..4 * l * a)
            .map(|i| {
                let (c, y) = (i % (2 * l), i / (2 * l));
                quatro[y % 2 * 2 + c % 2][y / 2 * l + c / 2].clamp(0.0, 1.0)
            })
            .collect()
    }

    #[test]
    fn os_filtros_compilam() {
        let t = std::time::Instant::now();
        assert_eq!(compilados().unwrap().len(), FILTROS.len());
        println!("{:?}", t.elapsed());
        let v = camadas();
        assert!(v.iter().all(|(p, s)| arrumar(p, s).len() == PESOS));
        assert_eq!(v.iter().map(|(p, s)| p.len() + s.len()).sum::<usize>(), 12_340);
    }

    #[test]
    fn a_rede_da_placa_e_a_do_processador() {
        let t = Tela::com(false).unwrap();
        let m = Mesa::nova(&t.grafico.dispositivo, &t.grafico.contexto).unwrap();
        let mut x = Maximo::novo(&m).unwrap();
        let (l, a) = (48, 30);
        // Um desenho com bordas, curvas e um pouco de tudo.
        let v: Vec<u8> = (0..l * a)
            .map(|i| {
                let (x, y) = (i % l, i / l);
                let anel = ((x * x + y * y) as f32).sqrt() * 0.7;
                (128.0 + 90.0 * anel.sin()) as u8 / if x > y { 1 } else { 2 }
            })
            .collect();
        let f = Folha::nova(&m.dispositivo, (l as u32, a as u32), DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        let cores: Vec<u8> = v.iter().flat_map(|&v| [v, v, v, 255]).collect();
        unsafe {
            m.contexto
                .UpdateSubresource(&f.textura, 0, None, cores.as_ptr().cast(), l as u32 * 4, 0);
        }
        m.preparar();
        let (r, parte) = x.ampliar(&m, &f, [0.0, 0.0, l as f32, a as f32]).unwrap();
        m.soltar();
        assert_eq!(parte, [0.0, 0.0, 2.0 * l as f32, 2.0 * a as f32]);
        let (_, _, da_placa) = unsafe { t.ler(&r.textura) }.unwrap();
        let certo = rede_de_conferir(&v.iter().map(|&v| f32::from(v) / 255.0).collect::<Vec<_>>(), l);
        for (i, (p, c)) in da_placa.as_chunks::<4>().0.iter().zip(&certo).enumerate() {
            let p = (u32::from_le_bytes(*p) & 1023) as f32 / 1023.0;
            assert!((p - c).abs() < 0.006, "ponto {i}: {p} e {c}");
        }
    }
}
