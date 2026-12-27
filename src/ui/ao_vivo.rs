//! A imagem ao vivo, os botões de baixo e o painel de movimento.

use super::tema::*;
use super::{Acao, Enviar, Janela, Message, PRAZO_DA_TECLA, PRAZO_DO_BOTAO, Vista, ao};
use nucleo::dados::Camera;
use nucleo::onvif::{Ajuste, Falha, Imagem};
use nucleo::player::{Fase, Realce};
use std::rc::Rc;
use windows_reactor::*;

const LARGURA_DO_PAINEL: f64 = 288.0;
const VERDE: Color = Color::rgb(0x5b, 0xd1, 0x8b);
const AMARELO: Color = Color::rgb(0xf2, 0xb8, 0x4b);
const BRANCO: Color = Color::rgb(0xff, 0xff, 0xff);

/// `ocupado` é quando o teclado está em um controle que usa as setas.
pub fn tecla(k: VirtualKey, ctrl: bool, ocupado: bool, cheia: bool, v: f32) -> Option<Acao> {
    Some(match k {
        VirtualKey::S if ctrl => Acao::Foto,
        VirtualKey::R if ctrl => Acao::Gravar,
        VirtualKey(0x7A) => Acao::Cheia, // F11
        VirtualKey::ESCAPE if cheia => Acao::Cheia,
        _ if ctrl || ocupado => return None,
        VirtualKey::LEFT => Acao::Mover(-v, 0.0, PRAZO_DA_TECLA),
        VirtualKey::RIGHT => Acao::Mover(v, 0.0, PRAZO_DA_TECLA),
        VirtualKey::UP => Acao::Mover(0.0, v, PRAZO_DA_TECLA),
        VirtualKey::DOWN => Acao::Mover(0.0, -v, PRAZO_DA_TECLA),
        VirtualKey::F => Acao::Cheia,
        VirtualKey::M => Acao::Mudo,
        VirtualKey::G => Acao::Grade,
        VirtualKey(n @ 0x31..=0x39) => Acao::Escolher((n - 0x31) as usize),
        _ => return None,
    })
}

pub(super) fn duracao(s: u64) -> String {
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Um aviso curto por cima da imagem.
fn etiqueta(cor: Color, t: &str) -> Border {
    Border::new()
        .background(Color::argb(0xb0, 0, 0, 0))
        .corner_radius(4.0)
        .padding(Thickness::new(8.0, 4.0, 8.0, 4.0))
        .content(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Ellipse::new()
                        .width(8.0)
                        .height(8.0)
                        .fill(cor)
                        .vertical_alignment(VerticalAlignment::Center),
                    texto(t, LEGENDA).foreground(BRANCO),
                )),
        )
}

impl Janela {
    pub(super) fn ao_vivo(&self, context: &mut ViewContext<Self>) -> View {
        let e = context.sender();
        let imagem = self.imagens(context);
        if self.cheia {
            let mut v = vec![keyed("imagem", imagem)];
            if self.controles {
                v.push(keyed(
                    "barra",
                    self.barra(&e).vertical_alignment(VerticalAlignment::Bottom),
                ));
            }
            return Grid::new().keyed_children(v).into();
        }
        let mut v = vec![
            keyed("imagem", imagem),
            keyed("barra", self.barra(&e).grid_row(1).grid_column_span(2)),
        ];
        if self.estreita() {
            if self.por_cima {
                v.push(keyed(
                    "por-cima",
                    self.painel_da_camera(&e)
                        .background(ThemeBrush::SolidBackground)
                        .horizontal_alignment(HorizontalAlignment::Right),
                ));
            }
        } else if self.dados.painel {
            v.push(keyed("painel", self.painel_da_camera(&e).grid_column(1)));
        }
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .rows([GridLength::STAR, GridLength::Auto])
            .keyed_children(v)
            .into()
    }

    /// As câmeras mostradas, em uma grade tão quadrada quanto der.
    fn imagens(&self, context: &mut ViewContext<Self>) -> Border {
        let e = context.sender();
        let mostradas = self.mostradas();
        let quantas = mostradas.len().max(1);
        let colunas = (1..).find(|c| c * c >= quantas).unwrap_or(1);
        let celulas: Vec<_> = mostradas
            .enumerate()
            .map(|(lugar, i)| {
                keyed(
                    format!("{}-{}", self.vistas[i].n, self.montagem),
                    self.imagem(i, context)
                        .grid_row((lugar / colunas) as i32)
                        .grid_column((lugar % colunas) as i32),
                )
            })
            .collect();
        let camadas = vec![
            // Fica com o teclado: sem nenhum controle em foco, os atalhos não chegariam ao app.
            keyed(
                "foco",
                Button::new()
                    .element_ref(&self.foco)
                    .width(1.0)
                    .height(1.0)
                    .opacity(0.0)
                    .automation_name("Imagem ao vivo"),
            ),
            keyed(
                "grade",
                Grid::new()
                    .columns(vec![GridLength::STAR; colunas])
                    .rows(vec![GridLength::STAR; quantas.div_ceil(colunas)])
                    .keyed_children(celulas),
            ),
        ];
        let (ultimo, cheia) = (Rc::clone(&self.ponteiro), self.cheia);
        Border::new()
            .background(PRETO)
            .on_pointer_moved(move |p: PointerEventInfo| {
                // Mudanças na tela também geram este aviso, com o ponteiro parado.
                let (x, y) = ultimo.replace((p.window_x, p.window_y));
                if cheia && (p.window_x - x).abs() + (p.window_y - y).abs() > 1.0 {
                    _ = e.send(Message::Mexeu);
                }
            })
            .content(Grid::new().keyed_children(camadas))
    }

    fn imagem(&self, i: usize, context: &mut ViewContext<Self>) -> Border {
        let e = context.sender();
        let (vista, grade) = (&self.vistas[i], self.em_grade());
        let n = vista.n;
        if let Some(t) = &vista.tela {
            let (corrente, painel, envio) = (t.corrente(), vista.painel.clone(), e.clone());
            context.use_effect_guard(format!("video-{i}"), (n, self.montagem), move || {
                _ = painel.request_set_swap_chain(corrente, |_| {});
                painel.observe_surface_metrics(move |m| {
                    if let SwapChainPanelEvent::Metrics {
                        width,
                        height,
                        scale_x,
                        scale_y,
                        ..
                    } = m
                    {
                        let px = |d: f64, e: f32| (d * f64::from(e)).round() as u32;
                        _ = envio.send(Message::Medida(
                            n,
                            (px(width, scale_x), px(height, scale_y)),
                            (scale_x, scale_y),
                        ));
                    }
                })
            });
        }
        let aviso = if vista.fase == Fase::AoVivo {
            keyed("etiquetas", self.etiquetas(i))
        } else {
            keyed("situacao", self.situacao(i, &e))
        };
        let camadas = vec![
            keyed("painel", SwapChainPanel::new().element_ref(&vista.painel)),
            keyed("toque", self.toque(i, &e)),
            aviso,
        ];
        let contorno = if grade && i == self.dados.atual {
            Brush::from(ThemeBrush::Accent)
        } else {
            Brush::from(PRETO)
        };
        Border::new()
            .border_brush(contorno)
            .border_thickness(if grade { 2.0 } else { 0.0 })
            .content(Grid::new().keyed_children(camadas))
    }

    /// Por cima da imagem: o clique escolhe a câmera, o duplo amplia, e a roda do mouse aproxima.
    fn toque(&self, i: usize, e: &Enviar) -> Border {
        let (n, grade, envio) = (self.vistas[i].n, self.em_grade(), e.clone());
        let (entra, passa, sai) = (Rc::clone(&self.sobre), Rc::clone(&self.sobre), Rc::clone(&self.sobre));
        Border::new()
            .background(Color::argb(1, 0, 0, 0))
            // Depois do clique, o teclado é da imagem, e as setas continuam movendo a câmera.
            .is_tab_stop(true)
            .focus_on_pointer_release(true)
            .on_pointer_entered(move |_: PointerEventInfo| entra.set(Some(n)))
            .on_pointer_moved(move |_: PointerEventInfo| passa.set(Some(n)))
            .on_pointer_exited(move |_: PointerEventInfo| {
                if sai.get() == Some(n) {
                    sai.set(None);
                }
            })
            .on_pointer_pressed(move |p: PointerEventInfo| {
                if p.is_left_button_pressed {
                    _ = envio.send(Message::Acao(Acao::Escolher(i)));
                }
            })
            .on_double_tapped(ao(e, if grade { Acao::Ampliar(i) } else { Acao::Cheia }))
    }

    fn etiquetas(&self, i: usize) -> StackPanel {
        let c = &self.vistas[i];
        let nome = if self.vistas.len() > 1 {
            self.dados.cameras[i].rotulo()
        } else {
            "Ao vivo"
        };
        let mut v = Vec::new();
        if let Some(z) = c.tela.as_ref().map(|t| t.zoom()).filter(|z| *z > 1.0) {
            v.push(keyed(
                "zoom",
                etiqueta(BRANCO, &format!("Zoom {z:.1}×").replace('.', ",")),
            ));
        }
        v.push(keyed("vivo", etiqueta(VERDE, nome)));
        if let Some(t) = c.gravando {
            let t = format!("Gravando {}", duracao(t.elapsed().as_secs()));
            v.push(keyed("gravando", etiqueta(VERMELHO, &t)));
        }
        if let Some(pessoa) = c.movimento {
            let t = match (pessoa, c.gravando_movimento) {
                (true, true) => "Pessoa, gravando",
                (true, false) => "Pessoa",
                (false, true) => "Movimento, gravando",
                (false, false) => "Movimento",
            };
            v.push(keyed("movimento", etiqueta(AMARELO, t)));
        }
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .margin(12.0)
            // À esquerda, a câmera escreve a data e a marca.
            .horizontal_alignment(HorizontalAlignment::Right)
            .vertical_alignment(VerticalAlignment::Top)
            .is_hit_test_visible(false)
            .keyed_children(v)
    }

    /// No lugar da imagem, enquanto ela não vem.
    fn situacao(&self, i: usize, e: &Enviar) -> Border {
        let claro = |t: TextBlock| {
            t.foreground(BRANCO)
                .text_wrapping(TextWrapping::Wrap)
                .text_alignment(TextAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Center)
        };
        let (g, nome, detalhe) = match &self.vistas[i].fase {
            Fase::Conectando | Fase::AoVivo => ("", "Conectando…", String::new()),
            Fase::Caiu(t) => (
                glifo::SEM_SINAL,
                "Sem sinal da câmera",
                format!("Tentando de novo. Confira se ela está ligada e na mesma rede.\n{t}"),
            ),
            Fase::Senha => (
                glifo::CADEADO,
                "A câmera recusou o usuário ou a senha",
                "Use os da Conta da câmera, criada nas configurações avançadas do app Mercusys. Várias tentativas \
                 erradas seguidas bloqueiam a câmera por um tempo."
                    .into(),
            ),
        };
        let grade = self.em_grade();
        let mut v = Vec::new();
        if g.is_empty() {
            v.push(keyed(
                "anel",
                ProgressRing::new().is_active(true).width(36.0).height(36.0),
            ));
        } else {
            v.push(keyed("icone", icone(g, 40.0).foreground(BRANCO).opacity(APOIO)));
        }
        v.push(keyed(
            "nome",
            claro(texto(nome, if grade { CORPO } else { SUBTITULO })).font_weight(FontWeight::SEMI_BOLD),
        ));
        if self.vistas.len() > 1 {
            let t = self.dados.cameras[i].rotulo();
            v.push(keyed("camera", claro(texto(t, LEGENDA)).opacity(APOIO)));
        }
        if !detalhe.is_empty() {
            // Na grade não cabe tudo; o clique duplo abre a câmera com a explicação.
            if !grade {
                v.push(keyed(
                    "detalhe",
                    claro(texto(detalhe, CORPO)).opacity(APOIO).max_width(460.0),
                ));
            }
            let mut botoes = vec![keyed(
                "rever",
                forte().on_click(ao(e, Acao::Rever(i))).content("Rever a conexão"),
            )];
            // Sozinho, o app não repete uma senha recusada; o usuário pode, se a câmera só estava bloqueada.
            if self.vistas[i].fase == Fase::Senha {
                botoes.push(keyed(
                    "religar",
                    Button::new()
                        .on_click(ao(e, Acao::Religar(i)))
                        .content("Tentar de novo"),
                ));
            }
            v.push(keyed(
                "acoes",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .keyed_children(botoes),
            ));
        }
        Border::new().background(Color::argb(0xa0, 0, 0, 0)).content(
            StackPanel::new()
                .spacing(12.0)
                .margin(24.0)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center)
                .keyed_children(v),
        )
    }

    /// Enquanto o teclado está em `c`, as setas são dele, não da câmera.
    fn com_as_setas(&self, c: impl Into<View>) -> Border {
        let (entra, sai) = (Rc::clone(&self.digitando), Rc::clone(&self.digitando));
        Border::new()
            .on_got_focus(Callback::new(move |_| entra.set(true)))
            .on_lost_focus(Callback::new(move |_| sai.set(false)))
            .content(c)
    }

    fn barra(&self, e: &Enviar) -> Border {
        let d = &self.dados;
        let vista = self.vista();
        let ao_vivo = vista.is_some_and(|v| v.fase == Fase::AoVivo);
        let medidas = vista
            .and_then(|v| v.sessao.as_ref())
            .map(|s| s.medidas())
            .unwrap_or_default();
        let info = if ao_vivo && medidas.largura > 0 {
            let mut t = format!("{} × {}", medidas.largura, medidas.altura);
            if medidas.quadros > 0.0 && !self.estreita() {
                let mbps = format!("{:.1}", medidas.kbps / 1000.0).replace('.', ",");
                t += &format!(" · {:.0} quadros/s · {mbps} Mbps", medidas.quadros);
            }
            t
        } else {
            String::new()
        };
        let camera = self.dados.cameras.get(self.dados.atual).map_or("", Camera::rotulo);
        let gravando = vista.is_some_and(|v| v.gravando.is_some());
        let nome = if gravando {
            "Parar de gravar  (Ctrl+R)"
        } else {
            "Gravar  (Ctrl+R)"
        };
        let i = icone(if gravando { glifo::PARAR } else { glifo::GRAVAR }, 16.0);
        // Desligado, fica da cor dos outros botões desligados.
        let i = if ao_vivo || gravando { i.foreground(VERMELHO) } else { i };
        let estreita = self.estreita();
        let direita = StackPanel::new()
            .grid_column(2)
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .horizontal_alignment(HorizontalAlignment::Right)
            .vertical_alignment(VerticalAlignment::Center);
        let mut v = vec![keyed(
            "mudo",
            botao_icone(
                if d.mudo { glifo::MUDO } else { glifo::VOLUME },
                if d.mudo {
                    "Ouvir a câmera  (M)"
                } else {
                    "Tirar o som  (M)"
                },
                ao(e, Acao::Mudo),
            ),
        )];
        if !estreita {
            v.push(keyed(
                "volume",
                self.com_as_setas(
                    Slider::new()
                        .width(96.0)
                        .minimum(0.0)
                        .maximum(100.0)
                        .value((d.volume * 100.0).round())
                        .automation_name("Volume")
                        .on_value_changed(e.callback(|v: f64| Message::Acao(Acao::Volume(v / 100.0)))),
                ),
            ));
        }
        let alta = d.alta;
        v.push(keyed(
            "qualidade",
            self.com_as_setas(
                ComboBox::new()
                    .width(112.0)
                    .margin(Thickness::new(8.0, 0.0, 12.0, 0.0))
                    .automation_name("Qualidade")
                    .items_source(["Alta (2K)", "Leve (HD)"])
                    .selected_index(usize::from(!alta))
                    // Também avisa quando é o app que muda a opção.
                    .on_selection_changed(e.callback(move |i: Option<usize>| match i {
                        Some(i) if (i == 0) != alta => Message::Acao(Acao::Alta(i == 0)),
                        _ => Message::Nada,
                    })),
            ),
        ));
        v.push(keyed("realce", self.realce(e)));
        v.push(keyed(
            "preencher",
            botao_icone(
                glifo::PREENCHER,
                if d.preencher {
                    "Mostrar a imagem inteira"
                } else {
                    "Preencher o espaço"
                },
                ao(e, Acao::Preencher),
            ),
        ));
        if self.vistas.len() > 1 {
            let grade = self.em_grade();
            v.push(keyed(
                "grade",
                botao_icone(
                    if grade { glifo::UMA } else { glifo::GRADE },
                    if grade {
                        "Mostrar só a escolhida  (G)"
                    } else {
                        "Todas lado a lado  (G)"
                    },
                    ao(e, Acao::Grade),
                ),
            ));
        }
        if !self.cheia {
            v.push(keyed(
                "painel",
                botao_icone(
                    glifo::PAINEL,
                    if if estreita { self.por_cima } else { d.painel } {
                        "Esconder o painel"
                    } else {
                        "Mostrar o painel"
                    },
                    ao(e, Acao::Painel),
                ),
            ));
        }
        v.push(keyed(
            "cheia",
            botao_icone(
                if self.cheia { glifo::SAIR_DA_CHEIA } else { glifo::CHEIA },
                if self.cheia {
                    "Sair da tela cheia  (Esc)"
                } else {
                    "Tela cheia  (F)"
                },
                ao(e, Acao::Cheia),
            ),
        ));
        Border::new()
            .background(if self.cheia {
                Brush::from(ThemeBrush::SolidBackground)
            } else {
                Brush::from(ThemeBrush::CardBackground)
            })
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(Thickness::new(0.0, 1.0, 0.0, 0.0))
            .padding(Thickness::new(16.0, 8.0, 12.0, 8.0))
            .content(
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        // Estreita, não há lugar para os botões do meio ficarem no centro.
                        if estreita { GridLength::Auto } else { GridLength::STAR },
                    ])
                    .column_spacing(12.0)
                    .children((
                        StackPanel::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .children((
                                linha(camera, CORPO).font_weight(FontWeight::SEMI_BOLD),
                                linha(info, LEGENDA).opacity(APOIO),
                            )),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .width(48.0)
                                    .height(40.0)
                                    .padding(0.0)
                                    .is_enabled(ao_vivo)
                                    .automation_name("Tirar foto")
                                    .on_click(ao(e, Acao::Foto))
                                    .content(icone(glifo::FOTO, 16.0))
                                    .tooltip("Tirar foto  (Ctrl+S)"),
                                Button::new()
                                    .width(48.0)
                                    .height(40.0)
                                    .padding(0.0)
                                    .is_enabled(ao_vivo || gravando)
                                    .automation_name(if gravando { "Parar de gravar" } else { "Gravar" })
                                    .on_click(ao(e, Acao::Gravar))
                                    .content(i)
                                    .tooltip(nome),
                            )),
                        direita.keyed_children(v),
                    )),
            )
    }

    fn realce(&self, e: &Enviar) -> View {
        const NIVEIS: [(Realce, &str); 4] = [
            (Realce::Desligado, "Desligado"),
            (Realce::Leve, "Leve"),
            (Realce::Forte, "Forte"),
            (Realce::Maximo, "Máximo"),
        ];
        let atual = self.dados.realce;
        let itens = NIVEIS.iter().enumerate().map(|(i, (r, nome))| {
            MenuItem::item(
                i,
                if *r == atual {
                    format!("{nome} (em uso)")
                } else {
                    (*nome).into()
                },
            )
        });
        // Uma placa fraca fica com menos do que foi pedido, e isso precisa aparecer.
        let menos = self
            .vista()
            .and_then(|v| v.tela.as_ref())
            .and_then(|t| t.sem_folego())
            .filter(|_| atual != Realce::Desligado);
        let dica = menos.map_or("Realce da imagem, só na tela".into(), |t| format!("Realce {t}"));
        botao_cru(glifo::REALCE, "Realce da imagem")
            .menu(Menu::new(
                itens,
                e.callback(|k: Key| {
                    NIVEIS
                        .iter()
                        .enumerate()
                        .find(|(i, _)| k == Key::from(*i))
                        .map_or(Message::Nada, |(_, (r, _))| Message::Acao(Acao::Realce(*r)))
                }),
            ))
            .tooltip(dica)
    }

    fn painel_da_camera(&self, e: &Enviar) -> Border {
        let mut v = Vec::new();
        let Some(c) = self.vista() else {
            return Border::new();
        };
        match &c.pronta {
            Some(p) if p.ptz => {
                v.push(keyed("posicoes", Self::lista_de_posicoes(c, e)));
                v.push(keyed("mover", self.direcoes(e)));
            }
            Some(_) => v.push(keyed("fixa", explicacao("Esta câmera não se move."))),
            None => {
                let t = match &c.fora {
                    Some(Falha::Senha) => "Os comandos foram recusados. A imagem continua funcionando.",
                    Some(_) => "Os comandos da câmera não respondem. Tentando de novo…",
                    None => "Os comandos aparecem quando a câmera conectar.",
                };
                v.push(keyed("espera", explicacao(t)));
            }
        }
        if let Some(p) = &c.pronta
            && (p.taxa.is_some() || p.imagem.iter().any(Option::is_some))
        {
            v.push(keyed("ajustes", self.ajustes_da_imagem(p.imagem, p.taxa, e)));
        }
        Border::new()
            .width(LARGURA_DO_PAINEL)
            .border_brush(ThemeBrush::CardStroke)
            .border_thickness(Thickness::new(1.0, 0.0, 0.0, 0.0))
            .content(rolagem(StackPanel::new().spacing(28.0).margin(20.0).keyed_children(v)))
    }

    fn direcoes(&self, e: &Enviar) -> StackPanel {
        let v = self.dados.velocidade as f32;
        let seta = |g: &str, nome: &str, x: f32, y: f32, linha: i32, coluna: i32| {
            // Apertado, o botão repete o pedido; solto, o prazo acaba e a câmera para.
            RepeatButton::new()
                .delay(200)
                .interval(100)
                .width(64.0)
                .height(48.0)
                .grid_row(linha)
                .grid_column(coluna)
                .automation_name(nome)
                .on_click(ao(e, Acao::Mover(x * v, y * v, PRAZO_DO_BOTAO)))
                .content(icone(g, 16.0))
        };
        let tres = || [GridLength::Auto, GridLength::Auto, GridLength::Auto];
        StackPanel::new().spacing(12.0).children((
            linha("Mover", CORPO).font_weight(FontWeight::SEMI_BOLD),
            Grid::new()
                .horizontal_alignment(HorizontalAlignment::Center)
                .rows(tres())
                .columns(tres())
                .row_spacing(4.0)
                .column_spacing(4.0)
                .children((
                    seta(glifo::CIMA, "Mover para cima", 0.0, 1.0, 0, 1),
                    seta(glifo::ESQUERDA, "Mover para a esquerda", -1.0, 0.0, 1, 0),
                    seta(glifo::DIREITA, "Mover para a direita", 1.0, 0.0, 1, 2),
                    seta(glifo::BAIXO, "Mover para baixo", 0.0, -1.0, 2, 1),
                )),
            self.com_as_setas(
                Slider::new()
                    .header("Velocidade")
                    .minimum(10.0)
                    .maximum(100.0)
                    .step_frequency(10.0)
                    .value((self.dados.velocidade * 100.0).round())
                    .automation_name("Velocidade do movimento")
                    .on_value_changed(e.callback(|v: f64| Message::Acao(Acao::Velocidade(v / 100.0)))),
            ),
            explicacao("As setas do teclado também movem a câmera, e a roda do mouse aproxima a imagem"),
        ))
    }

    fn lista_de_posicoes(c: &Vista, e: &Enviar) -> StackPanel {
        let mut v = vec![keyed(
            "titulo",
            texto("Posições salvas", CORPO)
                .font_weight(FontWeight::SEMI_BOLD)
                .margin(Thickness::new(0.0, 0.0, 0.0, 4.0)),
        )];
        if c.posicoes.is_empty() {
            v.push(keyed(
                "nenhuma",
                explicacao("Aponte a câmera e salve a posição para voltar a ela com um clique"),
            ));
        }
        for p in &c.posicoes {
            let (posicao, envio) = (p.clone(), e.clone());
            v.push(keyed(
                p.id.clone(),
                Grid::new().columns([GridLength::STAR, GridLength::Auto]).children((
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .height(36.0)
                        .padding(Thickness::new(8.0, 0.0, 8.0, 0.0))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Ir para {}", p.nome))
                        .on_click(ao(e, Acao::IrPara(p.id.clone())))
                        .content(
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(12.0)
                                .children((icone(glifo::POSICAO, 16.0), linha(&p.nome, CORPO).max_width(160.0))),
                        ),
                    Border::new().grid_column(1).content(
                        botao_cru(glifo::MAIS, &format!("Opções de {}", p.nome)).menu(Menu::new(
                            [MenuItem::item(0usize, "Renomear"), MenuItem::item(1usize, "Apagar")],
                            envio.callback(move |k: Key| {
                                Message::Acao(if k == Key::from(0usize) {
                                    Acao::PedirRenomear(posicao.clone())
                                } else {
                                    Acao::PedirApagar(posicao.clone())
                                })
                            }),
                        )),
                    ),
                )),
            ));
        }
        v.push(keyed(
            "salvar",
            // Na mesma coluna das posições, como mais uma linha da lista.
            Button::new()
                .style(ButtonStyle::Subtle)
                .height(36.0)
                .padding(Thickness::new(8.0, 0.0, 8.0, 0.0))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .automation_name("Salvar a posição atual")
                .on_click(ao(e, Acao::PedirNome))
                .content(rotulado(glifo::SOMAR, "Salvar a posição atual").spacing(12.0)),
        ));
        StackPanel::new().spacing(4.0).keyed_children(v)
    }

    fn taxa_de_video(&self, a: Ajuste, e: &Enviar) -> StackPanel {
        let v = taxas(a);
        let atual = v.iter().position(|t| *t == a.valor.round() as u32);
        let nomes: Vec<String> = v
            .iter()
            .map(|t| {
                let m = format!("{:.1}", f64::from(*t) / 1000.0).replace('.', ",");
                format!("{} Mbps", m.trim_end_matches(",0"))
            })
            .collect();
        StackPanel::new().spacing(4.0).children((
            texto("Taxa de vídeo", CORPO),
            self.com_as_setas(
                ComboBox::new()
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .automation_name("Taxa de vídeo")
                    .items_source(nomes)
                    .selected_index(atual)
                    .on_selection_changed(e.callback(move |i: Option<usize>| match i {
                        Some(i) if Some(i) != atual => Message::Acao(Acao::Taxa(v[i])),
                        _ => Message::Nada,
                    })),
            ),
            explicacao("Mais taxa dá mais detalhe na qualidade Alta, e gravações maiores"),
        ))
    }

    fn ajustes_da_imagem(&self, ajustes: Imagem, taxa: Option<Ajuste>, e: &Enviar) -> Expander {
        /// Na mesma ordem de `onvif::Imagem`.
        const NOMES: [&str; 4] = ["Brilho", "Cor", "Contraste", "Nitidez"];
        let v = NOMES.iter().zip(ajustes).enumerate().filter_map(|(i, (nome, a))| {
            let a = a?;
            Some(keyed(
                *nome,
                self.com_as_setas(
                    Slider::new()
                        .header(*nome)
                        .minimum(a.minimo)
                        .maximum(a.maximo)
                        .value(a.valor)
                        .automation_name(*nome)
                        .on_value_changed(e.callback(move |v: f64| Message::Acao(Acao::Ajuste(i, v)))),
                ),
            ))
        });
        let mut v: Vec<_> = v.collect();
        if let Some(a) = taxa {
            v.push(keyed("taxa", self.taxa_de_video(a, e)));
        }
        Expander::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .header("Imagem da câmera")
            .content(StackPanel::new().spacing(8.0).keyed_children(v))
    }
}

/// As taxas que se pode escolher, da maior para a menor, contando a que está em uso.
fn taxas(a: Ajuste) -> Vec<u32> {
    let mut v: Vec<u32> = [1.0, 0.75, 0.5, 0.25]
        .map(|x| (a.maximo * x).max(a.minimo).round() as u32)
        .into();
    v.push(a.valor.round() as u32);
    v.sort_unstable_by(|a, b| b.cmp(a));
    v.dedup();
    v
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn escolha_de_taxas() {
        let de = |valor| {
            taxas(Ajuste {
                valor,
                minimo: 256.0,
                maximo: 2048.0,
            })
        };
        assert_eq!(de(819.0), [2048, 1536, 1024, 819, 512]);
        assert_eq!(de(2048.0), [2048, 1536, 1024, 512]);
    }

    #[test]
    fn atalhos() {
        let t =
            |k, ctrl, ocupado, cheia| tecla(k, ctrl, ocupado, cheia, 0.5).map_or(String::new(), |a| format!("{a:?}"));
        assert_eq!(t(VirtualKey::LEFT, false, false, false), "Mover(-0.5, 0.0, 1.2s)");
        assert_eq!(t(VirtualKey::UP, false, false, true), "Mover(0.0, 0.5, 1.2s)");
        // Em um controle deslizante, as setas são dele.
        assert_eq!(t(VirtualKey::LEFT, false, true, false), "");
        assert_eq!(t(VirtualKey::LEFT, true, false, false), "");
        assert_eq!(t(VirtualKey::S, true, true, false), "Foto");
        assert_eq!(t(VirtualKey::S, false, false, false), "");
        assert_eq!(t(VirtualKey(0x32), false, false, false), "Escolher(1)");
        assert_eq!(t(VirtualKey::ESCAPE, false, false, true), "Cheia");
        assert_eq!(t(VirtualKey::ESCAPE, false, false, false), "");
    }

    #[test]
    fn tempo_de_gravacao() {
        assert_eq!([5, 65, 3725].map(duracao), ["0:05", "1:05", "1:02:05"]);
    }
}
