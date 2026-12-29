//! Fluent Design: medidas, letras, ícones e as cores dos recursos do WinUI 3, como nos outros apps Shark.
//! Tudo em múltiplos de 4. A cor de destaque é a dos recursos do WinUI, que `cor` pinta de azul.

use windows_reactor::*;

pub const LEGENDA: f64 = 12.0;
pub const CORPO: f64 = 14.0;
pub const SUBTITULO: f64 = 20.0;
pub const TITULO: f64 = 28.0;
/// Distância do conteúdo até a borda da página.
pub const MARGEM: f64 = 36.0;
pub const CANTO: f64 = 8.0;
/// Opacidade do texto de apoio.
pub const APOIO: f64 = 0.75;

/// Atrás do vídeo, em qualquer tema.
pub const PRETO: Color = Color::rgb(0x00, 0x00, 0x00);
/// Gravando, ou gravado a pedido do usuário.
pub const VERMELHO: Color = Color::rgb(0xe8, 0x48, 0x4f);

/// Glifos da Segoe Fluent Icons.
pub mod glifo {
    pub const CAMERA: &str = "\u{E714}";
    pub const GRAVACOES: &str = "\u{E8B7}";
    pub const AJUSTES: &str = "\u{E713}";
    pub const CIMA: &str = "\u{E70E}";
    pub const BAIXO: &str = "\u{E70D}";
    pub const ESQUERDA: &str = "\u{E76B}";
    pub const DIREITA: &str = "\u{E76C}";
    pub const POSICAO: &str = "\u{E707}";
    pub const SOMAR: &str = "\u{E710}";
    pub const MAIS: &str = "\u{E712}";
    pub const FOTO: &str = "\u{E722}";
    pub const GRAVAR: &str = "\u{E7C8}";
    pub const PARAR: &str = "\u{E71A}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUDO: &str = "\u{E74F}";
    pub const CHEIA: &str = "\u{E740}";
    pub const SAIR_DA_CHEIA: &str = "\u{E73F}";
    pub const PAINEL: &str = "\u{E90D}";
    pub const REALCE: &str = "\u{E793}";
    pub const PREENCHER: &str = "\u{E799}";
    pub const GRADE: &str = "\u{E80A}";
    pub const UMA: &str = "\u{E7F4}";
    pub const BUSCA: &str = "\u{E721}";
    pub const PASTA: &str = "\u{E838}";
    pub const IMAGEM: &str = "\u{E91B}";
    pub const DISCO: &str = "\u{EDA2}";
    pub const TEMA: &str = "\u{E771}";
    pub const ATUALIZAR: &str = "\u{E895}";
    pub const COR: &str = "\u{E790}";
    pub const MOVIMENTO: &str = "\u{E805}";
    pub const SEM_SINAL: &str = "\u{EB5E}";
    pub const CADEADO: &str = "\u{E72E}";
}

pub fn texto(t: impl AsRef<str>, tamanho: f64) -> TextBlock {
    TextBlock::new()
        .text(t)
        .font_family(if tamanho >= SUBTITULO {
            "Segoe UI Variable Display"
        } else if tamanho <= LEGENDA {
            "Segoe UI Variable Small"
        } else {
            "Segoe UI Variable Text"
        })
        .font_size(tamanho)
        .vertical_alignment(VerticalAlignment::Center)
}

/// Uma linha, com reticências quando não cabe.
pub fn linha(t: impl AsRef<str>, tamanho: f64) -> TextBlock {
    texto(t, tamanho)
        .text_trimming(TextTrimming::CharacterEllipsis)
        .max_lines(1)
}

pub fn titulo(t: impl AsRef<str>) -> TextBlock {
    linha(t, TITULO)
        .font_weight(FontWeight::SEMI_BOLD)
        .automation_heading_level(AutomationHeadingLevel::Level1)
}

pub fn icone(g: &str, tamanho: f64) -> FontIcon {
    FontIcon::new().glyph(g).font_size(tamanho)
}

/// O ícone do app.
pub fn marca(tamanho: f64) -> Image {
    Image::new()
        .source_data(EncodedImage::from_static(include_bytes!(
            "../../assets/sharknvr-mini.png"
        )))
        .width(tamanho)
        .height(tamanho)
}

/// O botão principal de um lugar, na cor de destaque.
pub fn forte() -> Button {
    Button::new().style(ButtonStyle::Accent)
}

/// Botão discreto só com ícone; `nome` aparece na dica e nos leitores de tela.
pub fn botao_icone(g: &str, nome: &str, ao: Callback<()>) -> View {
    botao_cru(g, nome).on_click(ao).tooltip(nome)
}

/// O mesmo botão, para quem ainda vai pôr um menu ou desligá-lo.
pub fn botao_cru(g: &str, nome: &str) -> Button {
    Button::new()
        .style(ButtonStyle::Subtle)
        .width(40.0)
        .height(36.0)
        .padding(0.0)
        .automation_name(nome)
        .content(icone(g, 16.0))
}

pub fn rotulado(g: &str, nome: impl AsRef<str>) -> StackPanel {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(8.0)
        .children((
            icone(g, 16.0),
            TextBlock::new()
                .text(nome)
                .vertical_alignment(VerticalAlignment::Center),
        ))
}

pub fn cartao() -> Border {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(CANTO)
}

/// Página que rola na vertical.
pub fn rolagem(c: impl Into<View>) -> ScrollView {
    ScrollView::new()
        .horizontal_scroll_bar_visibility(ScrollingScrollBarVisibility::Hidden)
        .content(c)
}

/// Para conteúdo que não ocupa a largura toda. Alinhado pela própria rolagem, ele pode cair em meio pixel, e o
/// texto fica embaçado; dentro da grade, a posição é arredondada.
pub fn rolagem_solta(c: impl Into<View>) -> ScrollView {
    rolagem(Grid::new().children((c.into(),)))
}

/// Título de um grupo de ajustes.
pub fn secao(t: &str) -> TextBlock {
    texto(t, CORPO)
        .font_weight(FontWeight::SEMI_BOLD)
        .margin(Thickness::new(0.0, 24.0, 0.0, 4.0))
}

/// Texto de várias linhas, mais discreto.
pub fn explicacao(t: impl AsRef<str>) -> TextBlock {
    texto(t, LEGENDA).opacity(APOIO).text_wrapping(TextWrapping::Wrap)
}

/// Mensagem no meio da página, quando não há o que mostrar.
pub fn vazio(g: &str, nome: &str, detalhe: &str, acao: Option<View>) -> View {
    let mut v = vec![
        keyed("icone", icone(g, 48.0).opacity(0.6)),
        keyed(
            "nome",
            texto(nome, SUBTITULO)
                .font_weight(FontWeight::SEMI_BOLD)
                .horizontal_alignment(HorizontalAlignment::Center),
        ),
        keyed(
            "detalhe",
            texto(detalhe, CORPO)
                .opacity(APOIO)
                .max_width(480.0)
                .text_wrapping(TextWrapping::Wrap)
                .text_alignment(TextAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Center),
        ),
    ];
    if let Some(a) = acao {
        v.push(keyed(
            "acao",
            Border::new()
                .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Center)
                .content(a),
        ));
    }
    StackPanel::new()
        .spacing(12.0)
        .margin(24.0)
        .horizontal_alignment(HorizontalAlignment::Center)
        .vertical_alignment(VerticalAlignment::Center)
        .keyed_children(v)
        .into()
}
