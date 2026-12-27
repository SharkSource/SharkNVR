//! A régua do dia: 24 horas, uma faixa por câmera e uma marca em cada gravação.

use super::ao_vivo::duracao;
use super::tema::*;
use super::{Acao, Enviar, Janela, Message, ao};
use nucleo::gravacoes::{Arquivo, Tipo};
use nucleo::relogio::Data;
use std::path::PathBuf;
use windows_reactor::*;

const DIA: f64 = 86_400.0;
/// O nome da câmera, ao lado da faixa dela.
const LARGURA_DO_NOME: f64 = 112.0;
const ALTURA: f64 = 28.0;
/// O mais estreito que ainda se vê e se acerta com o mouse.
const MENOR: f64 = 3.0;
/// Até que distância o clique ainda vale para uma marca.
const PERTO: f64 = 12.0;

/// Gravações do mesmo tipo que se encostam na escala da régua viram uma marca só.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Marca {
    tipo: Tipo,
    x: f64,
    largura: f64,
    de: Data,
    ate: Data,
    quantas: usize,
}

fn nome(t: Tipo, n: usize) -> &'static str {
    match (t, n) {
        (Tipo::Movimento, 1) => "movimento",
        (Tipo::Movimento, _) => "movimentos",
        (Tipo::Manual, 1) => "gravação",
        (Tipo::Manual, _) => "gravações",
        (Tipo::Foto, 1) => "foto",
        (Tipo::Foto, _) => "fotos",
    }
}

fn tinta(t: Tipo) -> Brush {
    match t {
        Tipo::Movimento => ThemeBrush::Accent.into(),
        Tipo::Manual => VERMELHO.into(),
        Tipo::Foto => ThemeBrush::PrimaryText.into(),
    }
}

/// `v` vem do mais novo para o mais antigo, todos do mesmo dia. Em pixels inteiros, para a marca sair nítida.
fn marcas(v: &[&Arquivo], largura: f64) -> Vec<Marca> {
    let mut m: Vec<Marca> = Vec::new();
    // O que o usuário pediu fica por cima do movimento.
    for tipo in [Tipo::Movimento, Tipo::Manual, Tipo::Foto] {
        for a in v.iter().rev().filter(|a| a.tipo == tipo) {
            let (de, dura) = (f64::from(a.quando.no_dia()), f64::from(a.dura));
            let x = (de / DIA * largura).floor().min(largura - MENOR);
            let fim = ((de + dura) / DIA * largura).ceil().clamp(x + MENOR, largura);
            match m.last_mut() {
                Some(u) if u.tipo == tipo && x <= u.x + u.largura => {
                    u.largura = u.largura.max(fim - u.x);
                    u.ate = a.quando;
                    u.quantas += 1;
                }
                _ => m.push(Marca {
                    tipo,
                    x,
                    largura: fim - x,
                    de: a.quando,
                    ate: a.quando,
                    quantas: 1,
                }),
            }
        }
    }
    m
}

/// A gravação mais perto do segundo `s` do dia, se houver uma a até `folga` segundos.
fn perto_de(v: &[(f64, f64, PathBuf)], s: f64, folga: f64) -> Option<&PathBuf> {
    let longe = |x: &(f64, f64, PathBuf)| (x.0 - s).max(s - x.1).max(0.0);
    v.iter()
        .min_by(|a, b| longe(a).total_cmp(&longe(b)))
        .filter(|x| longe(x) <= folga)
        .map(|x| &x.2)
}

impl Janela {
    fn passa(&self, a: &Arquivo) -> bool {
        self.filtro.is_none_or(|f| f == a.tipo)
    }

    /// Os dias com algum arquivo do tipo escolhido, do mais novo para o mais antigo.
    fn dias(&self) -> Vec<Data> {
        let mut v: Vec<Data> = self
            .arquivos
            .iter()
            .filter(|a| self.passa(a))
            .map(|a| a.quando)
            .collect();
        v.dedup_by_key(|d| d.dia());
        v
    }

    fn dia_mostrado(&self, dias: &[Data]) -> usize {
        dias.iter().position(|d| Some(d.dia()) == self.dia).unwrap_or(0)
    }

    /// Os arquivos do dia mostrado.
    pub(super) fn do_dia(&self) -> Vec<Arquivo> {
        let dias = self.dias();
        let Some(dia) = dias.get(self.dia_mostrado(&dias)).map(|d| d.dia()) else {
            return Vec::new();
        };
        let v = self.arquivos.iter().filter(|a| self.passa(a) && a.quando.dia() == dia);
        v.cloned().collect()
    }

    /// `v` são os arquivos do dia mostrado.
    pub(super) fn regua(&self, v: &[Arquivo], e: &Enviar) -> StackPanel {
        let (dias, hoje) = (self.dias(), Data::local());
        let atual = self.dia_mostrado(&dias);
        let mut linhas = vec![keyed("dia", Self::escolha_do_dia(&dias, atual, hoje, v, e))];

        let cameras = self.cameras_de(v);
        let com_nomes = cameras.len() > 1;
        let recuo = if com_nomes { LARGURA_DO_NOME } else { 0.0 };
        // Com a barra de navegação, que tem 48 de largura.
        let largura = (self.tamanho.0 - 48.0 - 2.0 * MARGEM - recuo).max(240.0).floor();
        let agora = (dias.get(atual).map(|d| d.dia()) == Some(hoje.dia()))
            .then(|| (f64::from(hoje.no_dia()) / DIA * largura).ceil());
        let mut faixas = Vec::new();
        for c in cameras {
            let seus: Vec<&Arquivo> = v.iter().filter(|a| self.camera_de(a) == c).collect();
            let mut linha_da_camera = vec![keyed("faixa", faixa(&seus, largura, agora, e).grid_column(1))];
            if com_nomes {
                let t = if c.is_empty() { "Sem nome" } else { &c };
                linha_da_camera.push(keyed(
                    "nome",
                    linha(t, LEGENDA)
                        .opacity(APOIO)
                        .max_width(LARGURA_DO_NOME - 12.0)
                        .horizontal_alignment(HorizontalAlignment::Left),
                ));
            }
            faixas.push(keyed(
                c.clone(),
                Grid::new()
                    .columns([GridLength::Pixel(recuo), GridLength::Pixel(largura)])
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .keyed_children(linha_da_camera),
            ));
        }
        linhas.push(keyed("faixas", StackPanel::new().spacing(4.0).keyed_children(faixas)));
        linhas.push(keyed(
            "horas",
            horas(largura).margin(Thickness::new(recuo, 0.0, 0.0, 0.0)),
        ));
        StackPanel::new()
            .margin(Thickness::new(MARGEM, 20.0, MARGEM, 12.0))
            .keyed_children(linhas)
    }

    /// Uma faixa para cada câmera do app, e para as que já saíram dele mas gravaram neste dia.
    fn cameras_de(&self, v: &[Arquivo]) -> Vec<String> {
        let mut nomes: Vec<String> = self.dados.cameras.iter().map(|c| c.rotulo().into()).collect();
        nomes.retain(|n| v.iter().any(|a| self.camera_de(a) == n));
        for a in v {
            let c = self.camera_de(a);
            if !nomes.iter().any(|n| n == c) {
                nomes.push(c.into());
            }
        }
        nomes
    }

    /// Os arquivos sem nome são da câmera única, se só houver uma.
    pub(super) fn camera_de<'a>(&'a self, a: &'a Arquivo) -> &'a str {
        match &self.dados.cameras[..] {
            [c] if a.camera.is_empty() => c.rotulo(),
            _ => &a.camera,
        }
    }

    fn escolha_do_dia(dias: &[Data], atual: usize, hoje: Data, v: &[Arquivo], e: &Enviar) -> Grid {
        let vizinho = |g: &str, nome: &str, i: Option<usize>| -> View {
            let d = i.and_then(|i| dias.get(i));
            let b = botao_cru(g, nome).is_enabled(d.is_some());
            match d {
                Some(d) => b.on_click(ao(e, Acao::Dia(d.dia()))).tooltip(nome),
                None => b.into(),
            }
        };
        let todos: Vec<_> = dias.iter().map(|d| d.dia()).collect();
        let legenda = [Tipo::Movimento, Tipo::Manual, Tipo::Foto].into_iter().filter_map(|t| {
            let n = v.iter().filter(|a| a.tipo == t).count();
            (n > 0).then(|| {
                keyed(
                    nome(t, 2),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Border::new()
                                .width(4.0)
                                .height(12.0)
                                .corner_radius(1.0)
                                .background(tinta(t))
                                .vertical_alignment(VerticalAlignment::Center),
                            texto(format!("{n} {}", nome(t, n)), LEGENDA).opacity(APOIO),
                        )),
                )
            })
        });
        Grid::new()
            .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
            .columns([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    // A seta, e não a borda invisível do botão, é que alinha com o título.
                    .margin(Thickness::new(-12.0, 0.0, 0.0, 0.0))
                    .keyed_children([
                        keyed("antes", vizinho(glifo::ESQUERDA, "Dia anterior", Some(atual + 1))),
                        // Refeita quando a lista muda: com outros itens, o WinUI perde a escolha.
                        keyed(
                            format!("dia-{}-{:?}", todos.len(), todos.first()),
                            ComboBox::new()
                                .width(224.0)
                                .automation_name("Dia")
                                .items_source(dias.iter().map(|d| d.dia_falado(hoje)))
                                .selected_index(atual)
                                .on_selection_changed(e.callback(move |i: Option<usize>| match i {
                                    Some(i) if i != atual && i < todos.len() => Message::Acao(Acao::Dia(todos[i])),
                                    _ => Message::Nada,
                                })),
                        ),
                        keyed("depois", vizinho(glifo::DIREITA, "Dia seguinte", atual.checked_sub(1))),
                    ]),
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .spacing(16.0)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Center)
                    .keyed_children(legenda.collect::<Vec<_>>()),
            ))
    }
}

fn faixa(v: &[&Arquivo], largura: f64, agora: Option<f64>, e: &Enviar) -> Border {
    let mut itens: Vec<View> = Vec::new();
    for h in (3..24).step_by(3) {
        itens.push(View::from(
            Border::new()
                .canvas_left((f64::from(h) / 24.0 * largura).round())
                .width(1.0)
                .height(ALTURA)
                .background(ThemeBrush::PrimaryText)
                .opacity(0.08),
        ));
    }
    for m in marcas(v, largura) {
        let dica = if m.quantas == 1 {
            let dura = v
                .iter()
                .find(|a| a.quando == m.de && a.tipo == m.tipo)
                .map_or(0, |a| a.dura);
            let dura = if dura > 0 {
                format!(", {}", duracao(dura.into()))
            } else {
                String::new()
            };
            format!("{}, {}{dura}", m.de.horario(), nome(m.tipo, 1))
        } else {
            let (de, ate) = (m.de.horario(), m.ate.horario());
            format!("{de} a {ate}, {} {}", m.quantas, nome(m.tipo, m.quantas))
        };
        itens.push(
            Border::new()
                .canvas_left(m.x)
                .canvas_top(4.0)
                .width(m.largura)
                .height(ALTURA - 8.0)
                .corner_radius(1.0)
                .background(tinta(m.tipo))
                .tooltip(dica),
        );
    }
    if let Some(x) = agora.filter(|x| *x < largura) {
        // O que ainda não aconteceu fica apagado.
        itens.push(View::from(
            Border::new()
                .canvas_left(x)
                .width(largura - x)
                .height(ALTURA)
                .background(ThemeBrush::SolidBackground)
                .opacity(0.6),
        ));
    }
    let alvos: Vec<(f64, f64, PathBuf)> = v
        .iter()
        .map(|a| {
            let de = f64::from(a.quando.no_dia());
            (de, de + f64::from(a.dura), a.caminho.clone())
        })
        .collect();
    let e = e.clone();
    Border::new()
        .width(largura)
        .height(ALTURA)
        .corner_radius(4.0)
        .background(ThemeBrush::CardBackground)
        .automation_name("Gravações ao longo do dia")
        .on_pointer_pressed(move |p: PointerEventInfo| {
            let por_pixel = DIA / largura;
            if let Some(c) = perto_de(&alvos, p.x * por_pixel, PERTO * por_pixel) {
                _ = e.send(Message::Acao(Acao::Marcar(c.clone())));
            }
        })
        .content(Canvas::new().width(largura).height(ALTURA).children(itens))
}

fn horas(largura: f64) -> Canvas {
    const LARGURA: f64 = 40.0;
    let itens = (0..=24).step_by(3).map(|h| {
        let x = f64::from(h) / 24.0 * largura;
        let (x, lado) = match h {
            0 => (0.0, TextAlignment::Left),
            24 => (largura - LARGURA, TextAlignment::Right),
            _ => ((x - LARGURA / 2.0).round(), TextAlignment::Center),
        };
        View::from(
            texto(format!("{h}h"), LEGENDA)
                .canvas_left(x)
                .canvas_top(4.0)
                .width(LARGURA)
                .text_alignment(lado)
                .opacity(APOIO),
        )
    });
    Canvas::new()
        .width(largura)
        .height(20.0)
        .horizontal_alignment(HorizontalAlignment::Left)
        .children(itens.collect::<Vec<_>>())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn arquivo(hora: &str, tipo: Tipo, dura: u32) -> Arquivo {
        Arquivo {
            caminho: hora.into(),
            tipo,
            quando: Data::do_arquivo(&format!("2026-01-01 {hora}")).unwrap(),
            camera: String::new(),
            bytes: 1,
            dura,
        }
    }

    #[test]
    fn marcas_na_escala() {
        // 864 pixels: cada um vale 100 segundos.
        let v = [
            arquivo("23.59.50", Tipo::Movimento, 30),
            arquivo("12.00.00", Tipo::Foto, 0),
            arquivo("06.01.00", Tipo::Movimento, 30),
            arquivo("06.00.00", Tipo::Movimento, 30),
            arquivo("01.00.00", Tipo::Manual, 1000),
        ];
        let m = marcas(&v.iter().collect::<Vec<_>>(), 864.0);
        let resumo: Vec<_> = m.iter().map(|m| (m.tipo, m.x, m.largura, m.quantas)).collect();
        assert_eq!(
            resumo,
            [
                (Tipo::Movimento, 216.0, 3.0, 2),
                (Tipo::Movimento, 861.0, 3.0, 1),
                (Tipo::Manual, 36.0, 10.0, 1),
                (Tipo::Foto, 432.0, 3.0, 1),
            ]
        );
    }

    #[test]
    fn o_clique_acha_a_mais_perto() {
        let v = [(100.0, 200.0, "a".into()), (500.0, 500.0, "b".into())];
        let achou = |s| perto_de(&v, s, 60.0).map(|p| p.to_str().unwrap());
        assert_eq!(
            [150.0, 250.0, 300.0, 450.0, 555.0, 600.0].map(achou),
            [Some("a"), Some("a"), None, Some("b"), Some("b"), None]
        );
    }
}
