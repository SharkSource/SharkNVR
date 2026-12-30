//! A câmera ao vivo, em três threads: a rede, a imagem com o som, e o disco. O disco lento não trava a imagem,
//! e a imagem lenta não atrasa a gravação.

use super::audio::Placa;
use super::decod::{Aac, Som, Video, iniciar_thread};
use super::disco::{self, Opcoes, Ordem};
use super::rede::{self, Fim};
use super::tela::{Quadro, Tela};
use super::{Codec, Pacote, SEGUNDO, Tempo, quadros};
use crate::gravacoes::Tipo;
use crate::onvif::Acesso;
use crate::trancar;
use retina::client::SessionGroup;
use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use windows_core::Result;

/// Folga para o Wi-Fi: esconde os soluços sem atrasar a imagem de forma visível.
const FOLGA: Tempo = SEGUNDO * 8 / 100;
/// Entre tentativas de voltar, dobrando até o máximo.
const ESPERA: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(15));
const FILA_DA_IMAGEM: usize = 400;
const FILA_DO_DISCO: usize = 3000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fase {
    Conectando,
    AoVivo,
    /// Vai tentar de novo sozinha.
    Caiu(String),
    /// Usuário ou senha recusados; não tenta de novo, para a câmera não bloquear.
    Senha,
}

#[derive(Clone, Debug)]
pub enum Aviso {
    Fase(Fase),
    Gravando {
        manual: bool,
        movimento: bool,
    },
    /// Uma gravação pedida pelo usuário terminou.
    Salvou(PathBuf),
    Foto(std::result::Result<PathBuf, String>),
    Falha(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medidas {
    pub largura: u32,
    pub altura: u32,
    pub quadros: f64,
    pub kbps: f64,
}

struct Estado {
    /// `f32` em bits; zero quando está mudo.
    volume: AtomicU32,
    /// O código da saída de som escolhida; nada é a padrão do Windows.
    saida: Mutex<Option<String>>,
    /// Escondida, a imagem não é decodificada.
    visivel: AtomicBool,
    medidas: Mutex<Medidas>,
    /// O disco não acompanhou, e isto já foi avisado.
    atrasado: AtomicBool,
}

enum ParaImagem {
    Pacote(Arc<Pacote>),
    Caiu,
    Foto(PathBuf),
}

#[derive(Clone, Copy)]
struct Pedido {
    alta: bool,
    fim: bool,
}

pub struct Sessao {
    pedido: watch::Sender<Pedido>,
    imagem: Option<SyncSender<ParaImagem>>,
    disco: Option<SyncSender<Ordem>>,
    estado: Arc<Estado>,
    threads: Vec<JoinHandle<()>>,
}

impl Sessao {
    pub fn nova(
        acesso: Acesso,
        alta: bool,
        tela: Arc<Tela>,
        opcoes: Opcoes,
        ao: impl Fn(Aviso) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let ao: Arc<dyn Fn(Aviso) + Send + Sync> = Arc::new(ao);
        let estado = Arc::new(Estado {
            volume: AtomicU32::new(0),
            saida: Mutex::default(),
            visivel: AtomicBool::new(true),
            medidas: Mutex::default(),
            atrasado: AtomicBool::new(false),
        });
        let (pedido, pedidos) = watch::channel(Pedido { alta, fim: false });
        let (imagem, da_imagem) = sync_channel(FILA_DA_IMAGEM);
        let (disco, do_disco) = sync_channel(FILA_DO_DISCO);
        let nomeada = |nome: &str| thread::Builder::new().name(nome.into());
        let mut s = Self {
            pedido,
            imagem: Some(imagem.clone()),
            disco: Some(disco.clone()),
            estado: Arc::clone(&estado),
            threads: Vec::new(),
        };
        let a = Arc::clone(&ao);
        s.threads
            .push(nomeada("disco").spawn(move || disco::gravar(&do_disco, opcoes, &*a))?);
        let (a, e) = (Arc::clone(&ao), Arc::clone(&estado));
        s.threads
            .push(nomeada("imagem").spawn(move || Imagem::nova(tela, e, &*a).seguir(&da_imagem))?);
        s.threads
            .push(nomeada("rede").spawn(move || conectar(&acesso, pedidos, &imagem, &disco, &estado, &*ao))?);
        Ok(s)
    }

    pub fn qualidade(&self, alta: bool) {
        self.pedido.send_if_modified(|p| {
            let mudou = p.alta != alta;
            p.alta = alta;
            mudou
        });
    }

    /// De 0 a 1.
    pub fn volume(&self, v: f64) {
        self.estado.volume.store((v as f32).clamp(0.0, 1.0).to_bits(), Relaxed);
    }

    /// O código de uma das `saidas`, ou nada para a padrão do Windows.
    pub fn saida(&self, id: Option<String>) {
        *trancar(&self.estado.saida) = id;
    }

    pub fn visivel(&self, sim: bool) {
        self.estado.visivel.store(sim, Relaxed);
    }

    pub fn medidas(&self) -> Medidas {
        *trancar(&self.estado.medidas)
    }

    fn ao_disco(&self, o: Ordem) {
        if let Some(d) = &self.disco {
            _ = d.try_send(o);
        }
    }

    pub fn gravar(&self, sim: bool) {
        self.ao_disco(Ordem::Manual(sim));
    }

    pub fn movimento(&self, sim: bool) {
        self.ao_disco(Ordem::Movimento(sim));
    }

    pub fn opcoes(&self, o: Opcoes) {
        self.ao_disco(Ordem::Opcoes(o));
    }

    /// Salva o quadro atual, inteiro, na pasta das gravações.
    pub fn foto(&self, o: &Opcoes) {
        if let Some(i) = &self.imagem {
            _ = i.try_send(ParaImagem::Foto(o.arquivo(Tipo::Foto).with_added_extension("png")));
        }
    }
}

impl Drop for Sessao {
    /// Espera as gravações serem fechadas.
    fn drop(&mut self) {
        self.pedido.send_modify(|p| p.fim = true);
        (self.imagem, self.disco) = (None, None);
        for t in self.threads.drain(..) {
            _ = t.join();
        }
    }
}

fn conectar(
    acesso: &Acesso,
    mut pedidos: watch::Receiver<Pedido>,
    imagem: &SyncSender<ParaImagem>,
    disco: &SyncSender<Ordem>,
    estado: &Estado,
    ao: &(dyn Fn(Aviso) + Send + Sync),
) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => return ao(Aviso::Falha(format!("Não foi possível iniciar a rede: {e}"))),
    };
    rt.block_on(async {
        let grupo = Arc::new(SessionGroup::default());
        let mut espera = ESPERA.0;
        loop {
            let p = *pedidos.borrow_and_update();
            if p.fim {
                break;
            }
            ao(Aviso::Fase(Fase::Conectando));
            let comeco = Instant::now();
            let entregar = |p: Arc<Pacote>| {
                // A fila cheia só acontece com a GPU ou o disco parados; o próximo quadro-chave conserta.
                _ = imagem.try_send(ParaImagem::Pacote(Arc::clone(&p)));
                let cheio = matches!(disco.try_send(Ordem::Pacote(p)), Err(TrySendError::Full(_)));
                if cheio && !estado.atrasado.swap(true, Relaxed) {
                    ao(Aviso::Falha("O disco não está acompanhando a gravação.".into()));
                }
            };
            let fim = tokio::select! {
                f = rede::receber(acesso, p.alta, &grupo, entregar) => Some(f),
                _ = pedidos.changed() => None,
            };
            _ = imagem.send(ParaImagem::Caiu);
            _ = disco.send(Ordem::Caiu);
            // A câmera aceita poucas conexões: a antiga é encerrada antes da próxima.
            _ = timeout(Duration::from_secs(2), grupo.await_teardown()).await;
            match fim {
                None => espera = ESPERA.0,
                Some(Fim::Senha) => {
                    ao(Aviso::Fase(Fase::Senha));
                    if pedidos.changed().await.is_err() {
                        break;
                    }
                }
                Some(Fim::Caiu(motivo)) => {
                    if comeco.elapsed() > ESPERA.1 {
                        espera = ESPERA.0;
                    }
                    ao(Aviso::Fase(Fase::Caiu(motivo)));
                    tokio::select! {
                        () = sleep(espera) => {}
                        _ = pedidos.changed() => {}
                    }
                    espera = (espera * 2).min(ESPERA.1);
                }
            }
        }
    });
}

/// Transforma a chegada irregular dos quadros em um passo regular.
#[derive(Default)]
struct Ritmo {
    /// Menor diferença vista entre a chegada e a marca do quadro.
    base: Option<Tempo>,
}

impl Ritmo {
    /// Quanto esperar para mostrar o quadro que acaba de chegar.
    fn espera(&mut self, pts: Tempo, agora: Tempo) -> Tempo {
        let atraso = agora - pts;
        let base = match self.base {
            // Um salto grande é uma pausa da rede ou outra contagem: recomeça daqui.
            Some(b) if atraso >= b && atraso < b + SEGUNDO => b + (atraso - b) / 200,
            _ => atraso,
        };
        self.base = Some(base);
        (pts + base + FOLGA - agora).clamp(0, FOLGA)
    }
}

struct Imagem<'a> {
    tela: Arc<Tela>,
    estado: Arc<Estado>,
    ao: &'a dyn Fn(Aviso),
    video: Option<Video>,
    /// Os cabeçalhos do vídeo que está sendo decodificado.
    config: Vec<u8>,
    ultimo: Option<Quadro>,
    versao: u32,
    ao_vivo: bool,
    ritmo: Ritmo,
    zero: Instant,
    alto: AltoFalante,
    conta: (Instant, u32, usize),
}

impl<'a> Imagem<'a> {
    fn nova(tela: Arc<Tela>, estado: Arc<Estado>, ao: &'a dyn Fn(Aviso)) -> Self {
        iniciar_thread();
        Self {
            versao: tela.versao(),
            tela,
            estado,
            ao,
            video: None,
            config: Vec::new(),
            ultimo: None,
            ao_vivo: false,
            ritmo: Ritmo::default(),
            zero: Instant::now(),
            alto: AltoFalante::default(),
            conta: (Instant::now(), 0, 0),
        }
    }

    fn seguir(mut self, fila: &Receiver<ParaImagem>) {
        loop {
            match fila.recv_timeout(Duration::from_millis(100)) {
                Ok(ParaImagem::Pacote(p)) if p.trilha.codec.eh_video() => {
                    self.contar(&p);
                    if self.quadro(&p).is_err() {
                        // Um quadro estragado: volta no próximo quadro-chave.
                        self.video = None;
                    }
                }
                Ok(ParaImagem::Pacote(p)) => {
                    let v = f32::from_bits(self.estado.volume.load(Relaxed));
                    self.alto.tocar(&p, v, &self.estado.saida);
                }
                Ok(ParaImagem::Caiu) => {
                    self.video = None;
                    self.ao_vivo = false;
                    self.ritmo = Ritmo::default();
                    self.alto = AltoFalante::default();
                    *trancar(&self.estado.medidas) = Medidas::default();
                }
                Ok(ParaImagem::Foto(p)) => self.foto(p),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            // A janela mudou de tamanho entre dois quadros.
            let v = self.tela.versao();
            if v != self.versao
                && let Some(q) = &self.ultimo
            {
                self.versao = v;
                _ = self.tela.mostrar(q, || true);
            }
        }
    }

    fn contar(&mut self, p: &Pacote) {
        if !self.ao_vivo {
            self.ao_vivo = true;
            self.conta = (Instant::now(), 0, 0);
            (self.ao)(Aviso::Fase(Fase::AoVivo));
        }
        self.conta.1 += 1;
        self.conta.2 += p.dados.len();
        let s = self.conta.0.elapsed().as_secs_f64();
        if s >= 2.0 {
            let mut m = trancar(&self.estado.medidas);
            m.quadros = f64::from(self.conta.1) / s;
            m.kbps = self.conta.2 as f64 * 8.0 / 1000.0 / s;
            self.conta = (Instant::now(), 0, 0);
        }
    }

    fn quadro(&mut self, p: &Arc<Pacote>) -> Result<()> {
        if !self.estado.visivel.load(Relaxed) {
            (self.video, self.ultimo) = (None, None);
            return Ok(());
        }
        if p.chave {
            let c = quadros::cabecalhos(p.trilha.codec, &p.dados);
            if !c.is_empty() && !quadros::mesma_imagem(p.trilha.codec, &c, &self.config) {
                self.video = None;
            }
            if self.video.is_none() {
                self.video = Some(Video::novo(&p.trilha, &self.tela)?);
            }
            if !c.is_empty() {
                if let Some(m) = quadros::medida(p.trilha.codec, &c) {
                    let mut e = trancar(&self.estado.medidas);
                    (e.largura, e.altura) = (m.largura, m.altura);
                }
                self.config = c;
            }
        }
        let Some(mut v) = self.video.take() else { return Ok(()) };
        // O decodificador cheio aceita de novo depois que a saída é retirada.
        while !v.enviar(p)? {
            match v.receber()? {
                Some(q) => self.mostrar(q)?,
                None => break,
            }
        }
        while let Some(q) = v.receber()? {
            self.mostrar(q)?;
        }
        self.video = Some(v);
        Ok(())
    }

    fn mostrar(&mut self, q: Quadro) -> Result<()> {
        let agora = (self.zero.elapsed().as_nanos() / 100) as Tempo;
        let espera = self.ritmo.espera(q.pts, agora);
        thread::sleep(Duration::from_nanos(espera as u64 * 100));
        self.versao = self.tela.versao();
        self.tela.mostrar(&q, || true)?;
        self.ultimo = Some(q);
        Ok(())
    }

    fn foto(&self, p: PathBuf) {
        let r = match &self.ultimo {
            Some(q) => self.tela.revelar(q).map_err(|e| e.message()),
            None => Err("ainda não há imagem".into()),
        };
        let r = r.and_then(|(l, a, v)| salvar_png(p, (l, a), v).map_err(|e| e.to_string()));
        (self.ao)(Aviso::Foto(r));
    }
}

/// Cria o arquivo sem trocar um que já exista: duas fotos no mesmo segundo têm o mesmo nome.
fn criar(p: PathBuf) -> io::Result<(File, PathBuf)> {
    let nome = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    for n in 1..100 {
        let p = match n {
            1 => p.clone(),
            _ => p.with_file_name(format!("{nome} (parte {n}).png")),
        };
        match File::create_new(&p) {
            Ok(f) => return Ok((f, p)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// `v` vem em BGRA. Devolve onde a foto ficou.
fn salvar_png(p: PathBuf, (l, a): (u32, u32), mut v: Vec<u8>) -> io::Result<PathBuf> {
    let n = v.len() / 4;
    for i in 0..n {
        let (de, para) = (i * 4, i * 3);
        let ponto = [v[de + 2], v[de + 1], v[de]];
        v[para..para + 3].copy_from_slice(&ponto);
    }
    v.truncate(n * 3);
    if let Some(p) = p.parent() {
        fs::create_dir_all(p)?;
    }
    let (f, p) = criar(p)?;
    let mut e = png::Encoder::new(io::BufWriter::new(f), l, a);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let mut e = e.write_header()?;
    e.write_image_data(&v)?;
    e.finish()?;
    Ok(p)
}

#[derive(Default)]
struct AltoFalante {
    placa: Option<Placa>,
    aac: Option<Aac>,
    som: Som,
    /// A que o usuário escolheu, como em `Estado`.
    saida: Option<String>,
    /// Quando a placa de som falhou; tenta de novo depois de um tempo.
    falhou: Option<Instant>,
}

impl AltoFalante {
    fn tocar(&mut self, p: &Pacote, volume: f32, saida: &Mutex<Option<String>>) {
        if volume <= 0.0 {
            self.placa = None;
            return;
        }
        let s = trancar(saida);
        if *s != self.saida {
            self.saida.clone_from(&s);
            // A nova não espera pelo erro da outra.
            (self.placa, self.falhou) = (None, None);
        }
        drop(s);
        if self.falhou.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        if self.tentar(p, volume).is_err() {
            (self.placa, self.aac) = (None, None);
            self.falhou = Some(Instant::now());
        } else {
            self.falhou = None;
        }
    }

    fn tentar(&mut self, p: &Pacote, volume: f32) -> Result<()> {
        if p.trilha.codec == Codec::Pcm {
            let v = p.dados.as_chunks::<2>().0;
            self.som.dados.clear();
            self.som
                .dados
                .extend(v.iter().map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0));
            (self.som.taxa, self.som.canais) = (p.trilha.taxa, p.trilha.canais.max(1));
        } else {
            let d = match &mut self.aac {
                Some(d) => d,
                None => self.aac.insert(Aac::novo(&p.trilha)?),
            };
            d.decodificar(p, &mut self.som)?;
        }
        let s = &self.som;
        if s.dados.is_empty() {
            return Ok(());
        }
        let serve = |a: &mut Placa| (a.taxa, a.canais) == (s.taxa, s.canais) && !a.trocou();
        if !self.placa.as_mut().is_some_and(serve) {
            self.placa = Some(Placa::abrir(s.taxa, s.canais, self.saida.as_deref())?);
        }
        let Some(a) = &mut self.placa else { return Ok(()) };
        a.volume(volume);
        let (livre, novos) = (a.livre()?, s.dados.len() / s.canais as usize);
        if a.vazia()? {
            // Começa com um pouco de silêncio, para o próximo pacote chegar a tempo.
            a.escrever(&[], (s.taxa as usize / 10).min(livre.saturating_sub(novos)))?;
        }
        // O som que não cabe é descartado: ao vivo, atraso é pior que um estalo.
        if a.livre()? >= novos {
            a.escrever(&s.dados, 0)?;
        }
        a.tocar()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn passo_regular() {
        const MS: Tempo = SEGUNDO / 1000;
        let mut r = Ritmo::default();
        // Chegam com até 50 ms de irregularidade e aparecem sempre a 66 ms um do outro.
        let mut antes = None;
        for (i, tarde) in [0, 50, 10, 40, 0, 30, 50, 5].into_iter().enumerate() {
            let pts = i as Tempo * 66 * MS;
            let agora = 1000 * MS + pts + tarde * MS;
            let mostrado = agora + r.espera(pts, agora);
            if let Some(a) = antes {
                let passo: Tempo = mostrado - a;
                assert!((passo - 66 * MS).abs() <= MS, "{passo}");
            }
            antes = Some(mostrado);
        }
        // Depois de uma pausa da rede, segue com a mesma folga em vez de acumular atraso.
        let pts = 9 * 66 * MS;
        assert_eq!(r.espera(pts, 1000 * MS + pts + 5 * SEGUNDO), FOLGA);
    }

    #[test]
    fn foto_em_png() {
        let p = std::env::temp_dir().join(format!("sharknvr-foto-{}/a.png", std::process::id()));
        let salvar = || salvar_png(p.clone(), (2, 1), vec![1, 2, 3, 0, 4, 5, 6, 0]).unwrap();
        assert_eq!(salvar(), p);
        assert_eq!(salvar(), p.with_file_name("a (parte 2).png"));
        let mut l = png::Decoder::new(io::BufReader::new(File::open(&p).unwrap()))
            .read_info()
            .unwrap();
        let mut b = [0; 6];
        l.next_frame(&mut b).unwrap();
        assert_eq!(b, [3, 2, 1, 6, 5, 4]);
        fs::remove_dir_all(p.parent().unwrap()).unwrap();
    }
}
