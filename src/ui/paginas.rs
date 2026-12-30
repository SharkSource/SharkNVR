//! As páginas: conexão, gravações e ajustes.

use super::ao_vivo::duracao;
use super::tema::*;
use super::{Acao, Campo, Conexao, Enviar, Janela, Message, ao};
use nucleo::atualizacao;
use nucleo::dados::{Cor, Tema};
use nucleo::gravacoes::{Arquivo, Tipo};
use nucleo::player::Saida;
use std::rc::Rc;
use windows_reactor::*;

/// Fixa, para a régua saber até onde rolar a lista.
pub(super) const ALTURA_DO_ARQUIVO: f64 = 40.0;
/// Dentro do botão de cada arquivo; a lista sai este tanto para a esquerda, e os ícones alinham com o título.
const RECUO: f64 = 12.0;
/// O máximo, para o olho não se perder entre o nome e o controle de cada linha.
const LARGURA_DOS_AJUSTES: f64 = 1000.0;

fn escolha<T: Copy + PartialEq + 'static>(
    nome: &str,
    opcoes: &'static [(&'static str, T)],
    atual: T,
    e: &Enviar,
    acao: fn(T) -> Acao,
) -> ComboBox {
    ComboBox::new()
        .width(240.0)
        .automation_name(nome)
        .items_source(opcoes.iter().map(|o| o.0))
        .selected_index(opcoes.iter().position(|o| o.1 == atual).unwrap_or(0))
        // Também avisa quando é o app que muda a opção.
        .on_selection_changed(e.callback(move |i: Option<usize>| match i.and_then(|i| opcoes.get(i)) {
            Some(o) if o.1 != atual => Message::Acao(acao(o.1)),
            _ => Message::Nada,
        }))
}

/// O que a lista de saídas de som mostra, e a escolhida nela. A escolhida continua na lista desconectada.
fn opcoes_de_som(ligadas: &[Saida], escolhida: Option<&Saida>) -> (Vec<(String, Option<Saida>)>, usize) {
    let mut v = vec![("Igual ao Windows".to_string(), None)];
    v.extend(ligadas.iter().map(|s| (s.nome.clone(), Some(s.clone()))));
    let Some(e) = escolhida else { return (v, 0) };
    let i = match ligadas.iter().position(|s| s.id == e.id) {
        Some(i) => i + 1,
        None => {
            v.push((format!("{} (desconectada)", e.nome), Some(e.clone())));
            v.len() - 1
        }
    };
    (v, i)
}

fn tamanho(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1 << 20);
    let t = if mb < 1.0 {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    } else if mb < 1024.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    };
    t.replace('.', ",")
}

/// Um ajuste em um cartão, com o controle à direita. Os ícones ficam todos em uma coluna.
fn ajuste(simbolo: impl Into<View>, nome: &str, detalhe: &str, controle: impl Into<View>) -> Border {
    let mut textos = vec![keyed("nome", texto(nome, CORPO).text_wrapping(TextWrapping::Wrap))];
    if !detalhe.is_empty() {
        textos.push(keyed("detalhe", explicacao(detalhe)));
    }
    cartao()
        .min_height(64.0)
        .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
        .content(
            Grid::new()
                .columns([GridLength::Pixel(20.0), GridLength::STAR, GridLength::Auto])
                .column_spacing(16.0)
                .children((
                    Border::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .content(simbolo),
                    StackPanel::new()
                        .grid_column(1)
                        .spacing(2.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .keyed_children(textos),
                    Border::new()
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .content(controle),
                )),
        )
}

fn cabecalho(nome: &str, detalhe: &str, botoes: Vec<KeyedView>) -> Grid {
    let mut textos = vec![keyed("nome", titulo(nome))];
    if !detalhe.is_empty() {
        textos.push(keyed("detalhe", linha(detalhe, CORPO).opacity(APOIO)));
    }
    Grid::new()
        .margin(Thickness::new(MARGEM, 24.0, MARGEM, 0.0))
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            StackPanel::new().keyed_children(textos),
            StackPanel::new()
                .grid_column(1)
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .vertical_alignment(VerticalAlignment::Center)
                .keyed_children(botoes),
        ))
}

fn com_cabecalho(cabecalho: impl Into<View>, corpo: impl Into<View>) -> View {
    Grid::new()
        .rows([GridLength::Auto, GridLength::STAR])
        .children((cabecalho.into(), Border::new().grid_row(1).content(corpo)))
        .into()
}

impl Janela {
    // Conexão.

    pub(super) fn pagina_da_conexao(&self, c: &Conexao, e: &Enviar) -> View {
        let campo = |nome: &'static str, exemplo: &str, t: &str, qual: Campo| {
            TextBox::new()
                .header(nome)
                .automation_name(nome)
                .placeholder_text(exemplo)
                .text(t)
                .on_text_changed(e.callback(move |t: Rc<str>| Message::Campo(qual, t.to_string())))
        };
        let mut v = vec![
            keyed(
                "titulo",
                titulo(if c.qual.is_some() {
                    "Mudar a conexão"
                } else {
                    "Conectar uma câmera"
                }),
            ),
            keyed(
                "explicacao",
                texto(
                    "No app do fabricante, crie um usuário e uma senha para a câmera. A opção costuma ficar nas \
                     configurações avançadas, com um nome como Conta da câmera. Use-os aqui, não os do app.",
                    CORPO,
                )
                .opacity(APOIO)
                .text_wrapping(TextWrapping::Wrap),
            ),
            keyed(
                "endereco",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        campo("Endereço da câmera", "192.168.0.20", &c.endereco, Campo::Endereco),
                        Button::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Bottom)
                            .is_enabled(!c.procurando)
                            .automation_name("Procurar na rede")
                            .on_click(ao(e, Acao::Procurar))
                            .content(rotulado(glifo::BUSCA, "Procurar")),
                    )),
            ),
        ];
        if c.procurando {
            v.push(keyed(
                "procurando",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        ProgressRing::new().is_active(true).width(16.0).height(16.0),
                        explicacao("Procurando câmeras na rede…"),
                    )),
            ));
        } else if let Some(a) = &c.achadas {
            if a.is_empty() {
                v.push(keyed(
                    "nenhuma",
                    explicacao(
                        "Nenhuma câmera encontrada. Ela precisa estar ligada e na mesma rede. O endereço também \
                         aparece no app do fabricante, nas informações da câmera.",
                    ),
                ));
            }
            for x in a {
                let nome = if x.nome.is_empty() { "Câmera" } else { &x.nome };
                v.push(keyed(
                    x.host.clone(),
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Usar {nome}, {}", x.host))
                        .on_click(ao(e, Acao::Usar(x.host.clone())))
                        .content(rotulado(glifo::CAMERA, format!("{nome} em {}", x.host))),
                ));
            }
        }
        v.push(keyed(
            "usuario",
            campo("Usuário da Conta da câmera", "", &c.usuario, Campo::Usuario),
        ));
        v.push(keyed(
            "senha",
            PasswordBox::new()
                .header("Senha da Conta da câmera")
                .automation_name("Senha da Conta da câmera")
                .password(&c.senha)
                .on_password_changed(e.callback(|t: Rc<str>| Message::Campo(Campo::Senha, t.to_string()))),
        ));
        v.push(keyed(
            "nome",
            campo("Nome (opcional)", "Garagem, Portão…", &c.nome, Campo::NomeDaCamera),
        ));
        v.push(keyed(
            "guardada",
            explicacao("A senha fica neste computador, cifrada pelo Windows"),
        ));
        if let Some(t) = c.erro {
            v.push(keyed(
                "erro",
                InfoBar::new()
                    .is_open(true)
                    .is_closable(false)
                    .severity(InfoBarSeverity::Error)
                    .message(t),
            ));
        }
        let mut botoes = vec![keyed(
            "conectar",
            forte().on_click(ao(e, Acao::Conectar)).content("Conectar"),
        )];
        if !self.vistas.is_empty() {
            botoes.push(keyed(
                "cancelar",
                Button::new().on_click(ao(e, Acao::Desistir)).content("Cancelar"),
            ));
        }
        v.push(keyed(
            "botoes",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
                .keyed_children(botoes),
        ));
        if c.qual.is_none() && !self.dados.cameras.iter().any(|x| x.demonstracao) {
            v.push(keyed(
                "demonstracao",
                HyperlinkButton::new()
                    .margin(Thickness::new(-12.0, 0.0, 0.0, 0.0))
                    .on_click(ao(e, Acao::Demonstracao))
                    .content("Conhecer o app com uma câmera de demonstração"),
            ));
        }
        rolagem_solta(
            StackPanel::new()
                .spacing(12.0)
                .width(480.0)
                .margin(MARGEM)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center)
                .keyed_children(v),
        )
        .into()
    }

    // Gravações.

    pub(super) fn pagina_das_gravacoes(&self, e: &Enviar) -> View {
        const FILTROS: [(&str, Option<Tipo>); 4] = [
            ("Tudo", None),
            ("Gravações", Some(Tipo::Manual)),
            ("Movimento", Some(Tipo::Movimento)),
            ("Fotos", Some(Tipo::Foto)),
        ];
        let v: Vec<Arquivo> = self
            .arquivos
            .iter()
            .filter(|a| self.filtro.is_none_or(|f| f == a.tipo))
            .cloned()
            .collect();
        let detalhe = match v.len() {
            0 => String::new(),
            1 => format!("1 arquivo, {}", tamanho(v[0].bytes)),
            n => format!("{n} arquivos, {}", tamanho(v.iter().map(|a| a.bytes).sum())),
        };
        let botoes = vec![
            keyed(
                "filtro",
                escolha("Mostrar", &FILTROS, self.filtro, e, Acao::Filtro).width(150.0),
            ),
            keyed(
                "pasta",
                Button::new()
                    .on_click(ao(e, Acao::AbrirPasta))
                    .automation_name("Abrir a pasta")
                    .content(rotulado(glifo::PASTA, "Abrir a pasta")),
            ),
        ];
        let topo = cabecalho("Gravações", &detalhe, botoes);
        if v.is_empty() {
            let (nome, detalhe) = if self.filtro.is_some() {
                ("Nada deste tipo", "Escolha Tudo para ver os outros arquivos.")
            } else {
                (
                    "Nenhuma gravação ainda",
                    "Grave ou tire fotos em Ao vivo. Em Ajustes, dá para gravar sozinho quando houver movimento.",
                )
            };
            return com_cabecalho(topo, vazio(glifo::GRAVACOES, nome, detalhe, None));
        }
        let v = self.do_dia();
        let regua = self.regua(&v, e);
        let nomes: Vec<String> = v.iter().map(|a| self.camera_de(a).into()).collect();
        let (n, envio, marcado) = (v.len(), e.clone(), self.marcado.clone());
        let lista = ItemsRepeater::new()
            .margin(Thickness::new(MARGEM - RECUO, 0.0, MARGEM, 24.0))
            .virtual_source(VirtualSource::new(
                self.versao,
                n,
                |i| i,
                move |i| arquivo(&v[i], &nomes[i], marcado.as_ref() == Some(&v[i].caminho), &envio),
            ));
        com_cabecalho(topo, com_cabecalho(regua, rolagem(lista).element_ref(&self.lista)))
    }

    // Ajustes.

    pub(super) fn pagina_dos_ajustes(&self, e: &Enviar) -> View {
        const TEMAS: [(&str, Tema); 3] = [
            ("Igual ao Windows", Tema::Sistema),
            ("Claro", Tema::Claro),
            ("Escuro", Tema::Escuro),
        ];
        const CORES: [(&str, Cor); 2] = [("Azul Shark", Cor::Shark), ("Igual ao Windows", Cor::Windows)];
        const LIMITES: [(&str, u32); 6] = [
            ("5 GB", 5),
            ("10 GB", 10),
            ("20 GB", 20),
            ("50 GB", 50),
            ("100 GB", 100),
            ("500 GB", 500),
        ];
        let d = &self.dados;
        let desenho = |g: &str| icone(g, 20.0);
        let mut v = vec![keyed("titulo", titulo("Ajustes")), keyed("t-camera", secao("Câmeras"))];
        for (i, (c, vista)) in d.cameras.iter().zip(&self.vistas).enumerate() {
            let detalhe = match &vista.pronta {
                Some(p) => format!(
                    "{} {} em {} · versão {}",
                    p.ficha.marca, p.ficha.modelo, c.host, p.ficha.versao
                ),
                None => format!("{} · sem comandos no momento", c.host),
            };
            let mut botoes = vec![keyed(
                "conexao",
                Button::new()
                    .automation_name(format!("Mudar {}", c.rotulo()))
                    .on_click(ao(e, Acao::Rever(i)))
                    .content("Mudar"),
            )];
            let (mut opcoes, envio) = (Vec::new(), e.clone());
            if vista.pronta.is_some() {
                opcoes.push(MenuItem::item(0usize, "Reiniciar"));
            }
            opcoes.push(MenuItem::item(1usize, "Remover do SharkNVR"));
            botoes.push(keyed(
                "opcoes",
                botao_cru(glifo::MAIS, &format!("Opções de {}", c.rotulo())).menu(Menu::new(
                    opcoes,
                    envio.callback(move |k: Key| {
                        Message::Acao(if k == Key::from(0usize) {
                            Acao::PedirReinicio(i)
                        } else {
                            Acao::PedirRemover(i)
                        })
                    }),
                )),
            ));
            v.push(keyed(
                format!("camera-{i}"),
                ajuste(
                    desenho(glifo::CAMERA),
                    c.rotulo(),
                    detalhe.trim(),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .keyed_children(botoes),
                ),
            ));
        }
        v.push(keyed(
            "adicionar",
            ajuste(
                desenho(glifo::SOMAR),
                "Adicionar câmera",
                "Pelo endereço ou procurando na sua rede",
                Button::new()
                    .automation_name("Adicionar câmera")
                    .on_click(ao(e, Acao::Adicionar))
                    .content("Adicionar"),
            ),
        ));
        v.push(keyed(
            "outros-ajustes",
            explicacao(
                "Visão noturna, luz, alarme, privacidade e áreas de detecção continuam no app do fabricante: a câmera \
                 não abre esses ajustes para outros programas.",
            )
            .margin(Thickness::new(0.0, 4.0, 0.0, 0.0)),
        ));

        v.push(keyed("t-gravacao", secao("Gravação")));
        v.push(keyed(
            "pasta",
            ajuste(
                desenho(glifo::PASTA),
                "Pasta das gravações e fotos",
                &self.pasta().display().to_string(),
                Button::new().on_click(ao(e, Acao::EscolherPasta)).content("Escolher"),
            ),
        ));
        v.push(keyed(
            "movimento",
            ajuste(
                desenho(glifo::MOVIMENTO),
                "Gravar quando houver movimento",
                "Começa 5 segundos antes e termina 10 segundos depois. Funciona enquanto o SharkNVR estiver aberto, \
                 com a detecção de movimento ligada no app do fabricante.",
                // Como no Windows 11: o estado antes, e a chave alinhada com os outros controles.
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(12.0)
                    .children((
                        texto(if d.gravar_movimento { "Ligado" } else { "Desligado" }, CORPO),
                        ToggleSwitch::new()
                            .is_on(d.gravar_movimento)
                            .width(40.0)
                            .min_width(0.0)
                            .automation_name("Gravar quando houver movimento")
                            .on_content("")
                            .off_content("")
                            .on_toggled(e.callback(|sim: bool| Message::Acao(Acao::GravarMovimento(sim)))),
                    )),
            ),
        ));
        v.push(keyed(
            "limite",
            ajuste(
                desenho(glifo::DISCO),
                "Espaço para as gravações de movimento",
                "Quando acaba, as mais antigas são apagadas. As que você mandou gravar e as fotos ficam.",
                escolha("Espaço para movimento", &LIMITES, d.limite, e, Acao::Limite).width(180.0),
            ),
        ));

        v.push(keyed("t-som", secao("Som")));
        let (opcoes, atual) = opcoes_de_som(&self.saidas, d.saida.as_ref());
        let nomes: Vec<String> = opcoes.iter().map(|o| o.0.clone()).collect();
        v.push(keyed(
            // Outra lista é outro controle: o do Windows perde a opção marcada quando as opções mudam.
            format!("saida-{}", nomes.join("|")),
            ajuste(
                desenho(glifo::VOLUME),
                "Saída de som",
                "Onde ouvir as câmeras. Se ela for desconectada, o som sai pela padrão do Windows até ela voltar.",
                ComboBox::new()
                    .width(280.0)
                    .automation_name("Saída de som")
                    .items_source(nomes)
                    .selected_index(atual)
                    // Também avisa quando é o app que muda a opção.
                    .on_selection_changed(e.callback(move |i: Option<usize>| {
                        match i.and_then(|i| opcoes.get(i).map(|o| (i, o))) {
                            Some((i, o)) if i != atual => Message::Acao(Acao::Saida(o.1.clone())),
                            _ => Message::Nada,
                        }
                    })),
            ),
        ));

        v.push(keyed("t-aparencia", secao("Aparência")));
        v.push(keyed(
            "tema",
            ajuste(
                desenho(glifo::TEMA),
                "Tema",
                "",
                escolha("Tema", &TEMAS, d.tema, e, Acao::Tema).width(180.0),
            ),
        ));
        v.push(keyed(
            "cor",
            ajuste(
                desenho(glifo::COR),
                "Cor de destaque",
                "",
                escolha("Cor de destaque", &CORES, d.cor, e, Acao::Cor).width(180.0),
            ),
        ));

        v.push(keyed("t-sobre", secao("Sobre")));
        let (instalado, estado) = (atualizacao::instalado(), &self.atualizacao);
        if !atualizacao::da_loja() {
            v.push(keyed(
                "sozinho",
                ajuste(
                    desenho(glifo::ATUALIZAR),
                    "Atualizar sozinho",
                    atualizacao::explicacao(),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(12.0)
                        .children((
                            texto(
                                if d.atualizar && instalado {
                                    "Ligado"
                                } else {
                                    "Desligado"
                                },
                                CORPO,
                            ),
                            ToggleSwitch::new()
                                .is_on(d.atualizar && instalado)
                                .is_enabled(instalado)
                                .width(40.0)
                                .min_width(0.0)
                                .automation_name("Atualizar sozinho")
                                .on_content("")
                                .off_content("")
                                .on_toggled(e.callback(|sim: bool| Message::Acao(Acao::AtualizarSozinho(sim)))),
                        )),
                ),
            ));
        }
        v.push(keyed(
            "sobre",
            ajuste(
                marca(20.0),
                concat!("SharkNVR ", env!("CARGO_PKG_VERSION")),
                &estado.texto().unwrap_or_else(|| {
                    if atualizacao::da_loja() {
                        "As imagens não saem da sua rede. Sem vínculo com fabricantes de câmeras."
                    } else {
                        "As imagens não saem da sua rede: o app só usa a internet para se atualizar. Sem vínculo com \
                         fabricantes de câmeras."
                    }
                    .into()
                }),
                Button::new()
                    .is_enabled(!estado.ocupado())
                    .on_click(ao(e, Acao::Atualizar))
                    .content(estado.botao()),
            ),
        ));
        // Uma coluna no meio, como nas Configurações do Windows: em toda a largura de uma tela grande, os controles
        // ficariam longe dos nomes. Com a barra de navegação, que tem 48, e as margens.
        let largura = (self.tamanho.0 - 48.0 - 2.0 * MARGEM)
            .clamp(400.0, LARGURA_DOS_AJUSTES)
            .floor();
        rolagem_solta(
            StackPanel::new()
                .spacing(4.0)
                .width(largura)
                .horizontal_alignment(HorizontalAlignment::Center)
                .margin(Thickness::new(MARGEM, 24.0, MARGEM, 36.0))
                .keyed_children(v),
        )
        .into()
    }
}

fn arquivo(a: &Arquivo, camera: &str, marcado: bool, e: &Enviar) -> View {
    let (g, nome) = match a.tipo {
        Tipo::Manual => (glifo::CAMERA, "Gravação"),
        Tipo::Movimento => (glifo::MOVIMENTO, "Movimento"),
        Tipo::Foto => (glifo::IMAGEM, "Foto"),
    };
    let (caminho, envio) = (a.caminho.clone(), e.clone());
    let numero = |t: String| texto(t, CORPO).text_alignment(TextAlignment::Right).opacity(APOIO);
    let dura = if a.dura > 0 {
        duracao(a.dura.into())
    } else {
        String::new()
    };
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .height(ALTURA_DO_ARQUIVO)
        .children((
            Button::new()
                .style(if marcado {
                    ButtonStyle::Default
                } else {
                    ButtonStyle::Subtle
                })
                .height(ALTURA_DO_ARQUIVO - 4.0)
                .padding(Thickness::new(RECUO, 0.0, RECUO, 0.0))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .automation_name(format!(
                    "Abrir {nome}, {}, {}, {camera}",
                    a.quando.dia_por_extenso(),
                    a.quando.horario()
                ))
                .on_click(ao(e, Acao::Abrir(a.caminho.clone())))
                .content(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(16.0)
                        .children((
                            icone(g, 16.0),
                            texto(a.quando.horario(), CORPO).width(64.0),
                            texto(nome, CORPO).width(88.0),
                            numero(dura).width(56.0),
                            numero(tamanho(a.bytes)).width(72.0),
                            linha(camera, CORPO)
                                .max_width(200.0)
                                .margin(Thickness::new(16.0, 0.0, 0.0, 0.0))
                                .opacity(APOIO),
                        )),
                ),
            Border::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .content(botao_cru(glifo::MAIS, "Mais opções").menu(Menu::new(
                    [
                        MenuItem::item(0usize, "Mostrar na pasta"),
                        MenuItem::item(1usize, "Apagar"),
                    ],
                    envio.callback(move |k: Key| {
                        Message::Acao(if k == Key::from(0usize) {
                            Acao::MostrarNaPasta(caminho.clone())
                        } else {
                            Acao::PedirApagarArquivo(caminho.clone())
                        })
                    }),
                ))),
        ))
        .into()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn saidas_de_som() {
        let s = |id: &str| Saida {
            id: id.into(),
            nome: format!("Fone {id}"),
        };
        let ligadas = [s("a"), s("b")];
        let (v, i) = opcoes_de_som(&ligadas, None);
        assert_eq!((v.len(), i, &v[0].1), (3, 0, &None));
        let (v, i) = opcoes_de_som(&ligadas, Some(&s("b")));
        assert_eq!((v.len(), &v[i]), (3, &("Fone b".into(), Some(s("b")))));
        let (v, i) = opcoes_de_som(&ligadas, Some(&s("c")));
        assert_eq!((v.len(), &v[i]), (4, &("Fone c (desconectada)".into(), Some(s("c")))));
    }

    #[test]
    fn tamanhos() {
        assert_eq!(
            [10, 300_000, 5 << 20, 1610 << 20].map(tamanho),
            ["1 KB", "293 KB", "5 MB", "1,6 GB"]
        );
    }
}
