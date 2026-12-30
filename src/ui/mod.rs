//! A janela: guarda o estado, recebe as ações e escolhe o que mostrar.

mod ao_vivo;
mod dialogos;
mod paginas;
mod regua;
mod tema;

use crate::{cor, roda, sistema};
use nucleo::achar::{self, Achada};
use nucleo::atualizacao;
use nucleo::controle::{Controle, Ordem, Pronta, Resposta};
use nucleo::dados::{Camera, Cor, Dados, Tema, endereco};
use nucleo::gravacoes::{self, Arquivo, Tipo};
use nucleo::onvif::{Acesso, Falha, Posicao};
use nucleo::player::{self, Aviso, Fase, Realce, Saida, Sessao, Tela};
use nucleo::simulada;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tema::*;
use windows_reactor::*;

const TAMANHO: (f64, f64) = (1220.0, 780.0);
const MINIMO: (f64, f64) = (720.0, 540.0);
/// Janelas mais estreitas que isto não têm lugar para o painel.
const COM_PAINEL: f64 = 860.0;
const RITMO: Duration = Duration::from_secs(1);
/// Em Ajustes, de quanto em quanto tempo se procuram fones e caixas ligados ou desligados.
const RITMO_DAS_SAIDAS: Duration = Duration::from_secs(2);
/// Em tela cheia, quanto os controles ficam depois que o mouse para.
const PARADO: Duration = Duration::from_secs(3);
const AVISO: Duration = Duration::from_secs(6);
/// Depois do último toque em um controle deslizante, o valor é enviado ou gravado.
const ASSENTAR: Duration = Duration::from_millis(300);
/// O botão apertado repete o pedido mais rápido que isto; soltou, a câmera para.
const PRAZO_DO_BOTAO: Duration = Duration::from_millis(350);
/// Uma tecla demora mais para começar a repetir. Ao soltá-la, a câmera para na hora.
const PRAZO_DA_TECLA: Duration = Duration::from_millis(1200);

/// Quanto cada passo da roda do mouse amplia a imagem.
const POR_VOLTA: f64 = 1.25;

pub fn abrir() -> windows_core::Result<()> {
    App::run_component::<Janela>(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pagina {
    AoVivo,
    Gravacoes,
    Ajustes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Campo {
    Endereco,
    Usuario,
    Senha,
    NomeDaCamera,
    /// O nome da posição a salvar.
    Nome,
}

#[derive(Clone, Debug)]
pub enum Acao {
    Ir(Pagina),
    // Conexão.
    Procurar,
    Usar(String),
    Conectar,
    Demonstracao,
    Adicionar,
    /// Abre os dados da conexão, com os atuais preenchidos.
    Rever(usize),
    Desistir,
    Religar(usize),
    PedirRemover(usize),
    // Várias câmeras.
    Escolher(usize),
    /// Mostra só esta.
    Ampliar(usize),
    Grade,
    // Movimento.
    Mover(f32, f32, Duration),
    Parar,
    Velocidade(f64),
    IrPara(String),
    PedirNome,
    PedirRenomear(Posicao),
    PedirApagar(Posicao),
    Ajuste(usize, f64),
    /// Em kbps.
    Taxa(u32),
    PedirReinicio(usize),
    // Ao vivo.
    Foto,
    Gravar,
    Mudo,
    Volume(f64),
    Alta(bool),
    Cheia,
    Preencher,
    Realce(Realce),
    Painel,
    // Gravações.
    Filtro(Option<Tipo>),
    /// Mostra as gravações do dia.
    Dia((i64, u32, u32)),
    /// Destaca na lista o arquivo escolhido na régua.
    Marcar(PathBuf),
    Abrir(PathBuf),
    MostrarNaPasta(PathBuf),
    AbrirPasta,
    PedirApagarArquivo(PathBuf),
    // Ajustes.
    EscolherPasta,
    GravarMovimento(bool),
    AtualizarSozinho(bool),
    /// O botão da atualização, que procura, baixa ou abre a página.
    Atualizar,
    Limite(u32),
    Saida(Option<Saida>),
    Tema(Tema),
    Cor(Cor),
    FecharAviso,
}

pub enum Message {
    Nada,
    Pronta(isize),
    Tamanho(f64, f64),
    Esquema(ColorScheme),
    Acao(Acao),
    Campo(Campo, String),
    Achadas(Vec<Achada>),
    /// Da conexão de número tal; as antigas são ignoradas.
    Video(u64, Aviso),
    Controle(u64, Resposta),
    Medida(u64, (u32, u32), (f32, f32)),
    /// A roda do mouse girou sobre a imagem, neste ponto dela, de 0 a 1.
    Rodou(u64, f64, (f64, f64)),
    Arquivos(Vec<Arquivo>),
    Pasta(Option<PathBuf>),
    ProcurarSaidas,
    Saidas(Vec<Saida>),
    Apagou(bool),
    Atualizacao(atualizacao::Estado),
    Tique,
    /// O tema já foi trocado por um instante, e pode voltar.
    Repintou,
    EnviarImagem(u64),
    /// Os controles deslizantes pararam: agora a escolha vai para o disco.
    Guardar,
    Mexeu,
    Esconder,
    SumirAviso,
    Dialogo(ContentDialogResult),
}

pub type Enviar = LocalSender<Message>;

pub fn ao(e: &Enviar, a: Acao) -> Callback<()> {
    e.callback(move |()| Message::Acao(a.clone()))
}

/// O que espera a resposta do usuário.
#[derive(Clone, Debug)]
enum Pergunta {
    Nome(String),
    Renomear(Posicao),
    ApagarPosicao(Posicao),
    ApagarArquivo(PathBuf),
    Reiniciar(usize),
    Remover(usize),
}

/// Os dados da conexão enquanto são digitados.
#[derive(Default)]
struct Conexao {
    /// A câmera que está sendo mudada; nada para uma nova.
    qual: Option<usize>,
    nome: String,
    endereco: String,
    usuario: String,
    senha: String,
    procurando: bool,
    /// `None` antes da primeira busca.
    achadas: Option<Vec<Achada>>,
    erro: Option<&'static str>,
}

/// Uma câmera na janela. Ficam na mesma ordem de `Dados::cameras`.
struct Vista {
    /// O número da conexão atual; muda ao reconectar.
    n: u64,
    tela: Option<Arc<Tela>>,
    painel: ElementRef<SwapChainPanel>,
    sessao: Option<Sessao>,
    controle: Option<Controle>,
    fase: Fase,
    fora: Option<Falha>,
    pronta: Option<Box<Pronta>>,
    posicoes: Vec<Posicao>,
    /// Há movimento agora, e se é uma pessoa.
    movimento: Option<bool>,
    /// Desde quando o usuário está gravando.
    gravando: Option<Instant>,
    gravando_movimento: bool,
}

impl Vista {
    fn nova(n: u64, tela: Option<Arc<Tela>>) -> Self {
        Self {
            n,
            tela,
            painel: ElementRef::new(),
            sessao: None,
            controle: None,
            fase: Fase::Conectando,
            fora: None,
            pronta: None,
            posicoes: Vec::new(),
            movimento: None,
            gravando: None,
            gravando_movimento: false,
        }
    }

    /// Fecha a conexão sem travar a janela: ela pode estar terminando uma gravação.
    fn desligar(self) -> Option<Arc<Tela>> {
        if let Some(s) = self.sessao {
            thread::spawn(move || drop(s));
        }
        self.tela
    }

    fn mandar(&self, o: Ordem) {
        if self.pronta.is_some()
            && let Some(c) = &self.controle
        {
            c.mandar(o);
        }
    }
}

pub struct Janela {
    janela: isize,
    dados: Rc<Dados>,
    /// Onde gravar enquanto o usuário não escolher outra pasta.
    padrao: PathBuf,
    esquema: ColorScheme,
    /// Um instante no tema contrário, para os controles buscarem a cor de destaque nova.
    repintando: Option<ComponentTimer>,
    contrario: WindowTheme,
    tamanho: (f64, f64),
    pagina: Pagina,

    /// Aberto quando não há câmera ou quando o usuário quer mudar a conexão.
    conexao: Option<Conexao>,
    vistas: Vec<Vista>,
    /// O número da última conexão aberta.
    vez: u64,
    /// A tecla de seta que está apertada.
    seta: Rc<Cell<Option<VirtualKey>>>,
    /// A conexão da câmera que está sob o mouse.
    sobre: Rc<Cell<Option<u64>>>,
    envio_da_imagem: Option<ComponentTimer>,
    a_guardar: Option<ComponentTimer>,
    relogio: Option<ComponentTimer>,

    /// Muda a cada vez que o painel de vídeo é criado.
    montagem: u64,
    /// O botão invisível que recebe o teclado.
    foco: ElementRef<Button>,
    /// A montagem que já recebeu o teclado.
    focada: u64,
    cheia: bool,
    controles: bool,
    /// O painel aberto por cima da imagem, quando a janela é estreita.
    por_cima: bool,
    parado: Option<ComponentTimer>,
    ponteiro: Rc<Cell<(f64, f64)>>,
    /// O teclado está em um controle que usa as setas ou as letras.
    digitando: Rc<Cell<bool>>,

    arquivos: Arc<Vec<Arquivo>>,
    filtro: Option<Tipo>,
    /// O dia mostrado; nada é o mais novo.
    dia: Option<(i64, u32, u32)>,
    marcado: Option<PathBuf>,
    lista: ElementRef<ScrollView>,
    /// Muda quando a lista virtualizada precisa ser refeita.
    versao: u64,

    /// As saídas de som conectadas; em dia só com os Ajustes abertos.
    saidas: Vec<Saida>,
    busca_das_saidas: Option<ComponentTimer>,

    pergunta: Option<Pergunta>,
    aviso: Option<(InfoBarSeverity, String)>,
    atualizacao: atualizacao::Estado,
    sumico: Option<ComponentTimer>,
}

impl Component for Janela {
    type Input = ();
    type Message = Message;

    fn create(_: &(), context: &ComponentContext<Self>) -> Self {
        let mut j = Self {
            janela: 0,
            dados: Rc::new(Dados::ler()),
            padrao: sistema::pasta_das_gravacoes(),
            esquema: ColorScheme::Dark,
            repintando: None,
            contrario: WindowTheme::System,
            tamanho: TAMANHO,
            pagina: Pagina::AoVivo,
            conexao: None,
            vistas: Vec::new(),
            vez: 0,
            seta: Rc::default(),
            sobre: Rc::default(),
            envio_da_imagem: None,
            a_guardar: None,
            relogio: None,
            montagem: 0,
            foco: ElementRef::new(),
            focada: 0,
            cheia: false,
            controles: true,
            por_cima: false,
            parado: None,
            ponteiro: Rc::default(),
            digitando: Rc::default(),
            arquivos: Arc::default(),
            filtro: None,
            dia: None,
            marcado: None,
            lista: ElementRef::new(),
            versao: 0,
            saidas: Vec::new(),
            busca_das_saidas: None,
            pergunta: None,
            aviso: None,
            atualizacao: atualizacao::Estado::default(),
            sumico: None,
        };
        if let Err(e) = cor::pintar(j.dados.cor == Cor::Shark) {
            eprintln!("cor: {e}");
        }
        _ = context.run_window(|w| {
            sistema::por_icone(w.as_raw() as isize);
            Message::Pronta(w.as_raw() as isize)
        });
        for i in 0..j.dados.cameras.len() {
            j.abrir_vista(context);
            j.religar(i, context);
        }
        if j.vistas.is_empty() {
            j.rever(None, context);
        }
        j
    }

    fn update(&mut self, m: Message, context: &ComponentContext<Self>) {
        match m {
            Message::Nada => {}
            Message::Atualizacao(e) => self.atualizacao = e,
            Message::Pronta(j) => self.janela = j,
            Message::Tamanho(l, a) => self.tamanho = (l, a),
            Message::Esquema(e) => self.esquema = e,
            Message::Acao(a) => self.agir(a, context),
            Message::Campo(c, t) => match (c, &mut self.conexao, &mut self.pergunta) {
                (Campo::Nome, _, Some(Pergunta::Nome(n) | Pergunta::Renomear(Posicao { nome: n, .. }))) => *n = t,
                (Campo::NomeDaCamera, Some(x), _) => x.nome = t,
                (Campo::Endereco, Some(x), _) => x.endereco = t,
                (Campo::Usuario, Some(x), _) => x.usuario = t,
                (Campo::Senha, Some(x), _) => x.senha = t,
                _ => {}
            },
            Message::Achadas(v) => {
                if let Some(c) = &mut self.conexao {
                    c.procurando = false;
                    if c.endereco.trim().is_empty()
                        && let [a] = &v[..]
                    {
                        c.endereco.clone_from(&a.host);
                    }
                    c.achadas = Some(v);
                }
            }
            Message::Video(n, a) => {
                if let Some(i) = self.da_conexao(n) {
                    self.do_video(i, a, context);
                }
            }
            Message::Controle(n, r) => {
                if let Some(i) = self.da_conexao(n) {
                    self.do_controle(i, r, context);
                }
            }
            Message::Rodou(n, voltas, onde) => {
                if self.vendo()
                    && let Some(t) = self.da_conexao(n).and_then(|i| self.vistas[i].tela.as_ref())
                {
                    t.ampliar(POR_VOLTA.powf(voltas), onde);
                }
            }
            Message::Medida(n, px, escala) => {
                if let Some(t) = self.da_conexao(n).and_then(|i| self.vistas[i].tela.as_ref()) {
                    t.redimensionar(px, escala);
                }
                // Só agora o painel está na tela; antes disso, o Windows ignora o pedido.
                if self.focada != self.montagem && px.0 > 0 {
                    self.focada = self.montagem;
                    _ = self.foco.request_focus();
                }
            }
            Message::Arquivos(v) => {
                self.arquivos = Arc::new(v);
                self.versao += 1;
            }
            Message::Pasta(p) => {
                if let Some(p) = p {
                    self.mudar_dados(|d| d.pasta = Some(p), context);
                    self.acertar_opcoes();
                }
            }
            Message::ProcurarSaidas => self.procurar_saidas(context),
            Message::Saidas(v) => {
                self.saidas = v;
                self.busca_das_saidas = (self.pagina == Pagina::Ajustes)
                    .then(|| context.set_timeout(RITMO_DAS_SAIDAS, Message::ProcurarSaidas));
            }
            Message::Apagou(certo) => {
                if !certo {
                    self.avisar(
                        InfoBarSeverity::Error,
                        "Não foi possível apagar: o arquivo pode estar aberto em outro programa.",
                        context,
                    );
                }
                self.listar(context);
            }
            Message::Tique => {
                self.relogio = None;
                self.acertar_relogio(context);
            }
            Message::Repintou => self.repintando = None,
            Message::EnviarImagem(n) => {
                self.envio_da_imagem = None;
                if let Some(v) = self.da_conexao(n).map(|i| &self.vistas[i])
                    && let Some(p) = &v.pronta
                {
                    v.mandar(Ordem::Imagem(p.imagem));
                }
            }
            Message::Guardar => self.guardar(context),
            Message::Mexeu => {
                self.controles = true;
                self.parado = self.cheia.then(|| context.set_timeout(PARADO, Message::Esconder));
            }
            Message::Esconder => {
                self.parado = None;
                self.controles = !self.cheia;
                if self.cheia {
                    // O controle em foco pode ser um dos que vão sumir.
                    self.digitando.set(false);
                    _ = self.foco.request_focus();
                }
            }
            Message::SumirAviso => (self.aviso, self.sumico) = (None, None),
            Message::Dialogo(r) => {
                self.digitando.set(false);
                let p = self.pergunta.take();
                if r == ContentDialogResult::Primary {
                    self.responder(p, context);
                }
            }
        }
    }

    fn view(&self, _: &(), context: &mut ViewContext<Self>) -> View {
        let e = context.sender();
        context.window_title("SharkNVR");
        context.window_visuals(
            WindowVisuals::new()
                .client_size(TAMANHO.0, TAMANHO.1)
                .constraints(WindowConstraints {
                    min_width: Some(MINIMO.0),
                    min_height: Some(MINIMO.1),
                    max_width: None,
                    max_height: None,
                })
                .backdrop(SystemBackdrop::Mica)
                .theme(match self.dados.tema {
                    _ if self.repintando.is_some() => self.contrario,
                    Tema::Sistema => WindowTheme::System,
                    Tema::Claro => WindowTheme::Light,
                    Tema::Escuro => WindowTheme::Dark,
                }),
        );
        let (sobre, rodou) = (Rc::clone(&self.sobre), e.clone());
        context.use_effect("roda", (), move || {
            roda::seguir(move |g| {
                let onde = (g.ponto.0 / g.tamanho.0, g.ponto.1 / g.tamanho.1);
                sobre
                    .get()
                    .is_some_and(|n| rodou.send(Message::Rodou(n, g.voltas, onde)))
            });
            None
        });
        context.on_window_size(context.callback(|t: WindowSize| Message::Tamanho(t.width, t.height)));
        context.on_color_scheme(context.callback(Message::Esquema));

        let mut camadas = Vec::new();
        if self.cheia {
            let v = self.ao_vivo(context);
            camadas.push(keyed("cheia", Border::new().grid_row_span(2).content(v)));
        } else {
            camadas.push(keyed("titulo", self.barra_de_titulo()));
            let v = self.navegacao(context);
            camadas.push(keyed("corpo", Border::new().grid_row(1).content(v)));
        }
        if let Some((peso, texto)) = &self.aviso {
            camadas.push(keyed(
                "aviso",
                InfoBar::new()
                    .grid_row(1)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .horizontal_alignment(HorizontalAlignment::Center)
                    .margin(Thickness::new(24.0, 24.0, 24.0, 84.0))
                    .is_open(true)
                    .severity(*peso)
                    .message(texto)
                    .on_closed(ao(&e, Acao::FecharAviso)),
            ));
        }
        let livre = self.pergunta.is_none() && self.conexao.is_none() && self.pagina == Pagina::AoVivo;
        let (digitando, seta, cheia, v) = (
            Rc::clone(&self.digitando),
            Rc::clone(&self.seta),
            self.cheia,
            self.dados.velocidade as f32,
        );
        let (envio, solta, soltou) = (e.clone(), Rc::clone(&self.seta), e.clone());
        Border::new()
            .background(Color::transparent())
            .on_preview_key_down(RoutedCallback::new(move |i: KeyEventInfo| {
                if !livre {
                    return false;
                }
                let ctrl = i.modifiers.contains(InputModifiers::CONTROL);
                let Some(a) = ao_vivo::tecla(i.key, ctrl, digitando.get(), cheia, v) else {
                    return false;
                };
                if matches!(a, Acao::Mover(..)) {
                    seta.set(Some(i.key));
                }
                envio.send(Message::Acao(a))
            }))
            .on_key_up(RoutedCallback::new(move |i: KeyEventInfo| {
                if solta.get() == Some(i.key) {
                    solta.set(None);
                    _ = soltou.send(Message::Acao(Acao::Parar));
                }
                false
            }))
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::STAR])
                    .keyed_children(camadas),
            )
            .content_dialog(self.dialogo(&e))
    }
}

impl Janela {
    fn agir(&mut self, a: Acao, context: &ComponentContext<Self>) {
        match a {
            Acao::Ir(p) => self.ir(p, context),
            Acao::Procurar => {
                if let Some(c) = &mut self.conexao
                    && !c.procurando
                {
                    c.procurando = true;
                    context.spawn_background(|_| Message::Achadas(achar::procurar()));
                }
            }
            Acao::Usar(host) => {
                if let Some(c) = &mut self.conexao {
                    c.endereco = host;
                }
            }
            Acao::Conectar => self.conectar(context),
            Acao::Demonstracao => self.demonstrar(context),
            Acao::Adicionar => {
                self.ir(Pagina::AoVivo, context);
                self.rever(None, context);
            }
            Acao::Rever(i) => {
                self.ir(Pagina::AoVivo, context);
                self.rever(Some(i), context);
            }
            Acao::Desistir => {
                self.conexao = None;
                self.digitando.set(false);
                self.montagem += 1;
                self.acertar_visivel();
            }
            Acao::Religar(i) => self.religar(i, context),
            Acao::Escolher(i) => self.escolher(i, context),
            Acao::Ampliar(i) => {
                self.escolher(i, context);
                if self.em_grade() {
                    self.agir(Acao::Grade, context);
                }
            }
            Acao::Grade => {
                if self.vistas.len() > 1 {
                    self.mudar_dados(|d| d.grade = !d.grade, context);
                    self.montagem += 1;
                    self.acertar_visivel();
                }
            }
            Acao::Mover(x, y, prazo) => self.mandar(Ordem::Mover(x, y, prazo)),
            Acao::Parar => self.mandar(Ordem::Parar),
            Acao::Velocidade(v) => {
                if (v - self.dados.velocidade).abs() > 0.01 {
                    self.deslizar(|d| d.velocidade = v.clamp(0.1, 1.0), context);
                }
            }
            Acao::IrPara(id) => self.mandar(Ordem::Ir(id)),
            Acao::PedirNome => {
                let n = self.vista().map_or(0, |v| v.posicoes.len()) + 1;
                self.pergunta = Some(Pergunta::Nome(format!("Posição {n}")));
            }
            Acao::PedirRenomear(p) => self.pergunta = Some(Pergunta::Renomear(p)),
            Acao::PedirApagar(p) => self.pergunta = Some(Pergunta::ApagarPosicao(p)),
            Acao::PedirReinicio(i) => self.pergunta = Some(Pergunta::Reiniciar(i)),
            Acao::PedirRemover(i) => self.pergunta = Some(Pergunta::Remover(i)),
            Acao::Ajuste(i, v) => {
                if let Some(x) = self.vistas.get_mut(self.dados.atual)
                    && let Some(a) = x.pronta.as_mut().and_then(|p| p.imagem[i].as_mut())
                    && (a.valor - v).abs() > 0.01
                {
                    a.valor = v;
                    self.envio_da_imagem = Some(context.set_timeout(ASSENTAR, Message::EnviarImagem(x.n)));
                }
            }
            Acao::Taxa(kbps) => self.mandar(Ordem::Taxa(kbps)),
            Acao::Foto => {
                if let Some(s) = self.vista().and_then(|v| v.sessao.as_ref()) {
                    s.foto(&self.dados.opcoes(&self.padrao, self.dados.atual));
                }
            }
            Acao::Gravar => {
                if let Some(v) = self.vista()
                    && let Some(s) = &v.sessao
                {
                    s.gravar(v.gravando.is_none());
                }
            }
            Acao::Mudo => {
                self.mudar_dados(|d| d.mudo = !d.mudo, context);
                self.acertar_volume();
            }
            Acao::Volume(v) => {
                if (v - self.dados.volume).abs() > 0.004 {
                    self.deslizar(|d| (d.volume, d.mudo) = (v.clamp(0.0, 1.0), false), context);
                    self.acertar_volume();
                }
            }
            Acao::Alta(sim) => {
                if sim != self.dados.alta {
                    self.mudar_dados(|d| d.alta = sim, context);
                    for s in self.sessoes() {
                        s.qualidade(sim);
                    }
                }
            }
            Acao::Cheia => self.por_cheia(!self.cheia, context),
            Acao::Preencher => {
                self.mudar_dados(|d| d.preencher = !d.preencher, context);
                for t in self.vistas.iter().filter_map(|v| v.tela.as_ref()) {
                    t.preencher(self.dados.preencher);
                }
            }
            Acao::Realce(r) => {
                self.mudar_dados(|d| d.realce = r, context);
                for t in self.vistas.iter().filter_map(|v| v.tela.as_ref()) {
                    t.realcar(r);
                }
            }
            Acao::Painel if self.estreita() => self.por_cima = !self.por_cima,
            Acao::Painel => self.mudar_dados(|d| d.painel = !d.painel, context),
            Acao::Filtro(f) => {
                self.filtro = f;
                self.marcado = None;
                self.versao += 1;
            }
            Acao::Dia(d) => {
                (self.dia, self.marcado) = (Some(d), None);
                self.versao += 1;
            }
            Acao::Marcar(p) => {
                if let Some(i) = self.do_dia().iter().position(|a| a.caminho == p) {
                    // Um pouco acima, para mostrar também o que veio antes.
                    let y = (i as f64 - 2.0).max(0.0) * paginas::ALTURA_DO_ARQUIVO;
                    _ = self.lista.request_scroll_to(0.0, y, true, |_| {});
                    self.marcado = Some(p);
                }
            }
            Acao::Abrir(p) => {
                if !sistema::abrir(self.janela, &p) {
                    self.avisar(
                        InfoBarSeverity::Error,
                        "Nenhum programa instalado abre este arquivo.",
                        context,
                    );
                }
            }
            Acao::MostrarNaPasta(p) => sistema::mostrar_na_pasta(&p),
            Acao::AbrirPasta => {
                let p = self.pasta();
                _ = std::fs::create_dir_all(&p);
                sistema::abrir(self.janela, &p);
            }
            Acao::PedirApagarArquivo(p) => self.pergunta = Some(Pergunta::ApagarArquivo(p)),
            Acao::EscolherPasta => {
                let j = self.janela;
                context.spawn_background(move |_| Message::Pasta(sistema::escolher_pasta(j)));
            }
            Acao::AtualizarSozinho(sim) => {
                if sim != self.dados.atualizar {
                    self.mudar_dados(|d| d.atualizar = sim, context);
                }
            }
            Acao::Atualizar => {
                let c = context.completion();
                self.atualizacao = self
                    .atualizacao
                    .agir(move |e| _ = c.clone().complete(Message::Atualizacao(e)));
            }
            Acao::GravarMovimento(sim) => {
                if sim != self.dados.gravar_movimento {
                    self.mudar_dados(|d| d.gravar_movimento = sim, context);
                    self.acertar_opcoes();
                }
            }
            Acao::Limite(n) => {
                self.mudar_dados(|d| d.limite = n, context);
                self.acertar_opcoes();
            }
            Acao::Saida(s) => {
                self.mudar_dados(|d| d.saida = s, context);
                self.acertar_volume();
            }
            Acao::Tema(t) => self.mudar_dados(|d| d.tema = t, context),
            Acao::Cor(c) => {
                if c != self.dados.cor {
                    self.mudar_dados(|d| d.cor = c, context);
                    if let Err(e) = cor::pintar(c == Cor::Shark) {
                        eprintln!("cor: {e}");
                    }
                    self.contrario = match self.esquema {
                        ColorScheme::Light => WindowTheme::Dark,
                        _ => WindowTheme::Light,
                    };
                    self.repintando = Some(context.set_timeout(Duration::from_millis(1), Message::Repintou));
                }
            }
            Acao::FecharAviso => (self.aviso, self.sumico) = (None, None),
        }
    }

    fn responder(&mut self, p: Option<Pergunta>, context: &ComponentContext<Self>) {
        match p {
            Some(Pergunta::Nome(n)) => {
                let n = n.trim();
                if !n.is_empty() {
                    self.mandar(Ordem::Salvar(n.into()));
                }
            }
            Some(Pergunta::Renomear(p)) => {
                let (i, nome) = (self.dados.atual, p.nome.trim());
                let v = self.vistas.get_mut(i).map(|v| &mut v.posicoes);
                if !nome.is_empty()
                    && let Some(x) = v.into_iter().flatten().find(|x| x.id == p.id)
                {
                    x.nome = nome.into();
                    self.mudar_dados(|d| _ = d.cameras[i].posicoes.insert(p.id, nome.into()), context);
                }
            }
            Some(Pergunta::ApagarPosicao(p)) => self.mandar(Ordem::Apagar(p.id)),
            Some(Pergunta::Reiniciar(i)) => {
                if let Some(v) = self.vistas.get(i) {
                    v.mandar(Ordem::Reiniciar);
                }
            }
            Some(Pergunta::Remover(i)) => self.remover(i, context),
            Some(Pergunta::ApagarArquivo(p)) => {
                context.spawn_background(move |_| Message::Apagou(sistema::apagar(&p)));
            }
            None => {}
        }
    }

    // Conexão.

    fn vista(&self) -> Option<&Vista> {
        self.vistas.get(self.dados.atual)
    }

    fn da_conexao(&self, n: u64) -> Option<usize> {
        self.vistas.iter().position(|v| v.n == n)
    }

    fn sessoes(&self) -> impl Iterator<Item = &Sessao> {
        self.vistas.iter().filter_map(|v| v.sessao.as_ref())
    }

    fn em_grade(&self) -> bool {
        self.dados.grade && self.vistas.len() > 1
    }

    /// As câmeras que aparecem em Ao vivo.
    fn mostradas(&self) -> std::ops::Range<usize> {
        if self.em_grade() {
            0..self.vistas.len()
        } else {
            let i = self.dados.atual;
            i..(i + 1).min(self.vistas.len())
        }
    }

    fn escolher(&mut self, i: usize, context: &ComponentContext<Self>) {
        if i >= self.vistas.len() || i == self.dados.atual {
            return;
        }
        self.mandar(Ordem::Parar);
        self.mudar_dados(|d| d.atual = i, context);
        if !self.em_grade() {
            self.montagem += 1;
            self.acertar_visivel();
        }
        self.acertar_volume();
    }

    fn rever(&mut self, qual: Option<usize>, context: &ComponentContext<Self>) {
        let mut c = Conexao {
            qual,
            ..Conexao::default()
        };
        if let Some(x) = qual.and_then(|i| self.dados.cameras.get(i)) {
            let padrao = (x.porta_onvif, x.porta_rtsp) == (achar::PORTA_ONVIF, 554);
            c.endereco = if padrao {
                x.host.clone()
            } else {
                format!("{}:{}:{}", x.host, x.porta_onvif, x.porta_rtsp)
            };
            c.usuario.clone_from(&x.usuario);
            c.nome.clone_from(&x.nome);
        }
        self.conexao = Some(c);
        self.acertar_visivel();
        if qual.is_none() {
            self.agir(Acao::Procurar, context);
        }
    }

    fn conectar(&mut self, context: &ComponentContext<Self>) {
        let Some(c) = &mut self.conexao else { return };
        let Some((host, porta_onvif, porta_rtsp)) = endereco(&c.endereco) else {
            c.erro = Some("Confira o endereço. Ele é parecido com 192.168.0.20.");
            return;
        };
        let mut outras = self.dados.cameras.iter().enumerate();
        if outras.any(|(i, x)| Some(i) != c.qual && x.host == host && x.porta_rtsp == porta_rtsp) {
            c.erro = Some("Esta câmera já está no SharkNVR.");
            return;
        }
        if c.usuario.trim().is_empty() || c.senha.is_empty() {
            c.erro = Some("Digite o usuário e a senha da Conta da câmera.");
            return;
        }
        let a = Acesso {
            host,
            porta_onvif,
            porta_rtsp,
            usuario: c.usuario.trim().into(),
            senha: std::mem::take(&mut c.senha),
        };
        let mut achada = c.achadas.iter().flatten();
        let nome = match c.nome.trim() {
            "" => achada.find(|x| x.host == a.host).map_or("", |x| &x.nome),
            n => n,
        };
        let (qual, nome) = (c.qual, self.dados.nome_livre(nome, c.qual));
        let camera = match Camera::nova(nome, &a) {
            Ok(x) => x,
            Err(_) => {
                c.erro = Some("O Windows não conseguiu cifrar a senha, e a câmera não foi guardada.");
                return;
            }
        };
        self.guardar_camera(qual, camera, context);
    }

    /// Para conhecer o app sem ter uma câmera, ou antes de configurar a sua.
    fn demonstrar(&mut self, context: &ComponentContext<Self>) {
        let nova = simulada::demonstracao().and_then(|a| Camera::nova("Demonstração".into(), &a));
        match nova {
            Ok(mut camera) => {
                camera.demonstracao = true;
                self.guardar_camera(None, camera, context);
            }
            Err(_) => {
                if let Some(c) = &mut self.conexao {
                    c.erro = Some("Não foi possível abrir a câmera de demonstração.");
                }
            }
        }
    }

    /// Põe a câmera na janela e nos dados, no lugar de outra ou no fim.
    fn guardar_camera(&mut self, qual: Option<usize>, camera: Camera, context: &ComponentContext<Self>) {
        self.conexao = None;
        self.digitando.set(false);
        let i = qual.unwrap_or(self.dados.cameras.len());
        self.mudar_dados(
            |d| {
                if i < d.cameras.len() {
                    let velha = std::mem::replace(&mut d.cameras[i], camera);
                    // No mesmo endereço, é a mesma câmera, com as mesmas posições.
                    if velha.host == d.cameras[i].host {
                        d.cameras[i].posicoes = velha.posicoes;
                    }
                } else {
                    d.cameras.push(camera);
                }
                d.atual = i;
            },
            context,
        );
        if i == self.vistas.len() {
            self.abrir_vista(context);
        }
        self.religar(i, context);
        self.acertar_volume();
    }

    fn abrir_vista(&mut self, context: &ComponentContext<Self>) {
        let tela = Tela::nova();
        if let Err(e) = &tela {
            let t = format!("Não foi possível usar a placa de vídeo: {}", e.message());
            self.avisar(InfoBarSeverity::Error, t, context);
        }
        let tela = tela.ok().map(Arc::new);
        if let Some(t) = &tela {
            t.preencher(self.dados.preencher);
            t.realcar(self.dados.realce);
        }
        self.vez += 1;
        self.vistas.push(Vista::nova(self.vez, tela));
    }

    fn remover(&mut self, i: usize, context: &ComponentContext<Self>) {
        if i >= self.vistas.len() {
            return;
        }
        self.vistas.remove(i).desligar();
        self.mudar_dados(
            |d| {
                d.cameras.remove(i);
                if d.atual > i || d.atual == d.cameras.len() {
                    d.atual = d.atual.saturating_sub(1);
                }
            },
            context,
        );
        self.montagem += 1;
        self.acertar_volume();
        self.acertar_visivel();
        // Os nomes dos arquivos dependem do número de cada câmera.
        self.acertar_opcoes();
        if self.vistas.is_empty() {
            self.ir(Pagina::AoVivo, context);
            self.rever(None, context);
        }
    }

    /// Fecha a conexão da câmera, se houver, e abre outra.
    fn religar(&mut self, i: usize, context: &ComponentContext<Self>) {
        self.vez += 1;
        let n = self.vez;
        let velha = std::mem::replace(&mut self.vistas[i], Vista::nova(n, None));
        let tela = velha.desligar();
        self.vistas[i].tela.clone_from(&tela);
        self.montagem += 1;
        let Some(tela) = tela else { return };
        tela.apagar();
        let Some(a) = self.dados.cameras[i].acesso() else {
            self.vistas[i].fase = Fase::Senha;
            let t = "A senha guardada não abre nesta conta do Windows. Digite-a de novo.";
            self.avisar_de(i, InfoBarSeverity::Warning, t, context);
            return;
        };
        let c = Mutex::new(context.completion());
        let ao = move |x| _ = nucleo::trancar(&c).clone().complete(Message::Video(n, x));
        match Sessao::nova(a, self.dados.alta, tela, self.dados.opcoes(&self.padrao, i), ao) {
            Ok(s) => self.vistas[i].sessao = Some(s),
            Err(e) => {
                let t = format!("Não foi possível iniciar o vídeo: {e}");
                self.avisar_de(i, InfoBarSeverity::Error, t, context);
            }
        }
        self.acertar_volume();
        self.acertar_visivel();
    }

    fn do_video(&mut self, i: usize, a: Aviso, context: &ComponentContext<Self>) {
        let salvou = |oque: &str, p: PathBuf| {
            let nome = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            format!("{oque}: {nome}")
        };
        let v = &mut self.vistas[i];
        match a {
            Aviso::Fase(f) => {
                // Os comandos só são ligados depois que a senha funcionou no vídeo: assim, uma senha errada
                // conta uma vez só no bloqueio da câmera.
                if f == Fase::AoVivo
                    && v.controle.is_none()
                    && let Some(a) = self.dados.cameras[i].acesso()
                {
                    let (c, n) = (Mutex::new(context.completion()), v.n);
                    v.controle = Some(Controle::novo(a, move |r| {
                        _ = nucleo::trancar(&c).clone().complete(Message::Controle(n, r));
                    }));
                }
                v.fase = f;
                self.acertar_relogio(context);
            }
            Aviso::Gravando { manual, movimento } => {
                v.gravando = manual.then(|| v.gravando.unwrap_or_else(Instant::now));
                v.gravando_movimento = movimento;
                self.acertar_relogio(context);
                if self.pagina == Pagina::Gravacoes {
                    self.listar(context);
                }
            }
            // O nome do arquivo já diz a câmera.
            Aviso::Salvou(p) => self.avisar(InfoBarSeverity::Success, salvou("Gravação salva", p), context),
            Aviso::Foto(Ok(p)) => self.avisar(InfoBarSeverity::Success, salvou("Foto salva", p), context),
            Aviso::Foto(Err(t)) => {
                self.avisar_de(i, InfoBarSeverity::Error, format!("A foto não foi salva: {t}"), context);
            }
            Aviso::Falha(t) => self.avisar_de(i, InfoBarSeverity::Error, t, context),
        }
    }

    fn do_controle(&mut self, i: usize, r: Resposta, context: &ComponentContext<Self>) {
        let v = &mut self.vistas[i];
        match r {
            Resposta::Pronta(mut p) => {
                if self.dados.cameras[i].taxa_fixa {
                    p.taxa = None;
                }
                let modelo = p.ficha.modelo.clone();
                v.fora = None;
                v.pronta = Some(p);
                if self.dados.cameras[i].nome.is_empty() {
                    let nome = self.dados.nome_livre(&modelo, Some(i));
                    self.mudar_dados(|d| d.cameras[i].nome = nome, context);
                    self.acertar_opcoes();
                }
            }
            Resposta::Posicoes(mut p) => {
                let mut c = self.dados.cameras[i].clone();
                let esqueceu = c.nomear(&mut p);
                v.posicoes = p;
                if esqueceu {
                    self.mudar_dados(|d| d.cameras[i] = c, context);
                }
            }
            Resposta::Taxa(t) => {
                if let Some(p) = &mut v.pronta {
                    p.taxa = t;
                }
            }
            Resposta::TaxaFixa => {
                if let Some(p) = &mut v.pronta {
                    p.taxa = None;
                }
                self.mudar_dados(|d| d.cameras[i].taxa_fixa = true, context);
                self.avisar_de(
                    i,
                    InfoBarSeverity::Warning,
                    "Esta câmera não troca a taxa de vídeo: ela responde que sim e mantém a de antes.",
                    context,
                );
            }
            Resposta::Movimento(sim, pessoa) => {
                v.movimento = sim.then_some(pessoa || v.movimento == Some(true));
                if let Some(s) = &v.sessao {
                    s.movimento(sim);
                }
            }
            Resposta::Feito(t) => self.avisar_de(i, InfoBarSeverity::Success, t, context),
            Resposta::Falhou(f) => {
                self.avisar_de(i, InfoBarSeverity::Warning, format!("Não deu certo: {f}."), context);
            }
            Resposta::Fora(f) => v.fora = Some(f),
        }
    }

    /// Para a câmera escolhida.
    fn mandar(&self, o: Ordem) {
        if let Some(v) = self.vista() {
            v.mandar(o);
        }
    }

    // Estado.

    fn ir(&mut self, p: Pagina, context: &ComponentContext<Self>) {
        if p == self.pagina {
            return;
        }
        self.pagina = p;
        self.digitando.set(false);
        match p {
            Pagina::AoVivo => self.montagem += 1,
            Pagina::Gravacoes => self.listar(context),
            Pagina::Ajustes => self.procurar_saidas(context),
        }
        self.acertar_visivel();
        self.acertar_relogio(context);
    }

    fn pasta(&self) -> PathBuf {
        self.dados.pasta.clone().unwrap_or_else(|| self.padrao.clone())
    }

    fn listar(&self, context: &ComponentContext<Self>) {
        let (p, antes) = (self.pasta(), Arc::clone(&self.arquivos));
        context.spawn_background(move |_| Message::Arquivos(gravacoes::listar(&p, &antes)));
    }

    fn procurar_saidas(&mut self, context: &ComponentContext<Self>) {
        self.busca_das_saidas = None;
        if self.pagina == Pagina::Ajustes {
            context.spawn_background(|_| Message::Saidas(player::saidas()));
        }
    }

    /// A janela não tem lugar para o painel ao lado da imagem.
    fn estreita(&self) -> bool {
        self.tamanho.0 < COM_PAINEL
    }

    fn vendo(&self) -> bool {
        self.pagina == Pagina::AoVivo && self.conexao.is_none()
    }

    fn acertar_visivel(&self) {
        let (vendo, mostradas) = (self.vendo(), self.mostradas());
        for (i, v) in self.vistas.iter().enumerate() {
            if let Some(s) = &v.sessao {
                s.visivel(vendo && mostradas.contains(&i));
            }
        }
    }

    /// Só se ouve a câmera escolhida, na saída de som escolhida.
    fn acertar_volume(&self) {
        for (i, v) in self.vistas.iter().enumerate() {
            if let Some(s) = &v.sessao {
                s.saida(self.dados.saida.as_ref().map(|x| x.id.clone()));
                let ouvir = i == self.dados.atual && !self.dados.mudo;
                s.volume(if ouvir { self.dados.volume } else { 0.0 });
            }
        }
    }

    fn acertar_opcoes(&self) {
        for (i, v) in self.vistas.iter().enumerate() {
            if let Some(s) = &v.sessao {
                s.opcoes(self.dados.opcoes(&self.padrao, i));
            }
        }
    }

    /// Mantém as medidas e o tempo de gravação em dia, e o computador acordado quando preciso.
    fn acertar_relogio(&mut self, context: &ComponentContext<Self>) {
        let vendo = self.vendo() && self.vistas.iter().any(|v| v.fase == Fase::AoVivo);
        let gravando = self.vistas.iter().any(|v| v.gravando.is_some())
            || self.dados.gravar_movimento && self.sessoes().next().is_some();
        sistema::manter_acesa(vendo, gravando);
        if vendo && self.relogio.is_none() {
            self.relogio = Some(context.set_timeout(RITMO, Message::Tique));
        }
    }

    /// Com mais de uma câmera, diz de qual é o aviso.
    fn avisar_de(&mut self, i: usize, s: InfoBarSeverity, t: impl Into<String>, context: &ComponentContext<Self>) {
        let t = t.into();
        let t = if self.vistas.len() > 1 {
            format!("{}: {t}", self.dados.cameras[i].rotulo())
        } else {
            t
        };
        self.avisar(s, t, context);
    }

    fn avisar(&mut self, s: InfoBarSeverity, t: impl Into<String>, context: &ComponentContext<Self>) {
        self.aviso = Some((s, t.into()));
        self.sumico = Some(context.set_timeout(AVISO, Message::SumirAviso));
    }

    fn mudar_dados(&mut self, f: impl FnOnce(&mut Dados), context: &ComponentContext<Self>) {
        f(Rc::make_mut(&mut self.dados));
        self.guardar(context);
    }

    /// Como `mudar_dados`, para o que muda muitas vezes por segundo: só o último valor é gravado.
    fn deslizar(&mut self, f: impl FnOnce(&mut Dados), context: &ComponentContext<Self>) {
        f(Rc::make_mut(&mut self.dados));
        self.a_guardar = Some(context.set_timeout(ASSENTAR, Message::Guardar));
    }

    fn guardar(&mut self, context: &ComponentContext<Self>) {
        self.a_guardar = None;
        if let Err(e) = self.dados.guardar() {
            let t = format!("Não foi possível guardar as suas escolhas: {e}");
            self.avisar(InfoBarSeverity::Warning, t, context);
        }
    }

    fn por_cheia(&mut self, sim: bool, context: &ComponentContext<Self>) {
        if sim != self.cheia {
            self.cheia = sim;
            self.controles = true;
            self.parado = sim.then(|| context.set_timeout(PARADO, Message::Esconder));
            self.montagem += 1;
            sistema::tela_cheia(self.janela, sim);
        }
    }

    // Moldura.

    fn barra_de_titulo(&self) -> TitleBar {
        TitleBar::new().left_header(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(12.0)
                .margin(Thickness::new(16.0, 0.0, 8.0, 0.0))
                .children((marca(20.0), texto("SharkNVR", LEGENDA))),
        )
    }

    fn navegacao(&self, context: &mut ViewContext<Self>) -> View {
        const ITENS: [(&str, &str, &str, Pagina); 3] = [
            ("vivo", glifo::CAMERA, "Ao vivo", Pagina::AoVivo),
            ("gravacoes", glifo::GRAVACOES, "Gravações", Pagina::Gravacoes),
            ("ajustes", glifo::AJUSTES, "Ajustes", Pagina::Ajustes),
        ];
        let e = context.sender();
        let atual = self.pagina;
        let item = |i: &(&'static str, &'static str, &'static str, Pagina)| {
            keyed(
                i.0,
                NavigationViewItem::new()
                    .tag(i.0)
                    .icon(Icon::font(i.1))
                    .is_selected(i.3 == atual)
                    .content(i.2),
            )
        };
        let conteudo = match atual {
            Pagina::AoVivo => match &self.conexao {
                Some(c) => self.pagina_da_conexao(c, &e),
                None => self.ao_vivo(context),
            },
            Pagina::Gravacoes => self.pagina_das_gravacoes(&e),
            Pagina::Ajustes => self.pagina_dos_ajustes(&e),
        };
        NavigationView::new()
            .pane_display_mode(NavigationViewPaneDisplayMode::LeftCompact)
            .open_pane_length(200.0)
            .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .is_settings_visible(false)
            .keyed_menu_items(ITENS[..2].iter().map(item))
            .keyed_footer_menu_items(ITENS[2..].iter().map(item))
            .on_selected_tag_changed(e.callback(move |t: Option<Rc<str>>| {
                // Também avisa quando é o app que troca de página.
                match ITENS.iter().find(|i| Some(i.0) == t.as_deref()) {
                    Some(i) if i.3 != atual => Message::Acao(Acao::Ir(i.3)),
                    _ => Message::Nada,
                }
            }))
            .content(conteudo)
            .into()
    }
}
