//! Os comandos da câmera em uma thread própria, na ordem em que foram dados, e outra que espera os avisos de
//! movimento.

use crate::onvif::{Acesso, Ajuste, Cliente, Falha, Ficha, Imagem, Posicao, Resultado};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

const NOVA_TENTATIVA: Duration = Duration::from_secs(10);
/// Se o fim do movimento não for avisado, ele acaba sozinho.
const MOVIMENTO_ESQUECIDO: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub enum Ordem {
    /// Direita e cima são positivos. Sem outra ordem igual dentro do prazo, a câmera para: assim ela não fica
    /// girando se a janela travar.
    Mover(f32, f32, Duration),
    Parar,
    Ir(String),
    Salvar(String),
    Apagar(String),
    Imagem(Imagem),
    /// Em kbps.
    Taxa(u32),
    Reiniciar,
}

/// O que a câmera disse de si.
#[derive(Clone, Debug)]
pub struct Pronta {
    pub ficha: Ficha,
    pub ptz: bool,
    pub imagem: Imagem,
    /// A do melhor vídeo, em kbps.
    pub taxa: Option<Ajuste>,
}

#[derive(Clone, Debug)]
pub enum Resposta {
    Pronta(Box<Pronta>),
    /// A que a câmera está usando depois da troca.
    Taxa(Option<Ajuste>),
    /// A câmera diz que aceita outra taxa, mas fica com a de antes.
    TaxaFixa,
    Posicoes(Vec<Posicao>),
    /// Começou ou acabou; o segundo diz se é uma pessoa.
    Movimento(bool, bool),
    Feito(&'static str),
    Falhou(Falha),
    /// Ainda sem comandos; `Senha` não é tentada de novo.
    Fora(Falha),
}

type Ao = Arc<dyn Fn(Resposta) + Send + Sync>;

pub struct Controle {
    ordens: Sender<Ordem>,
    fim: Arc<AtomicBool>,
}

impl Controle {
    pub fn novo(acesso: Acesso, ao: impl Fn(Resposta) + Send + Sync + 'static) -> Self {
        let (ordens, fila) = channel();
        let fim = Arc::new(AtomicBool::new(false));
        let f = Arc::clone(&fim);
        thread::spawn(move || trabalhar(&acesso, &fila, &f, &(Arc::new(ao) as Ao)));
        Self { ordens, fim }
    }

    pub fn mandar(&self, o: Ordem) {
        _ = self.ordens.send(o);
    }
}

impl Drop for Controle {
    fn drop(&mut self) {
        self.fim.store(true, Relaxed);
    }
}

fn trabalhar(acesso: &Acesso, fila: &Receiver<Ordem>, fim: &Arc<AtomicBool>, ao: &Ao) {
    let c = loop {
        if fim.load(Relaxed) {
            return;
        }
        match Cliente::conectar(acesso) {
            Ok(c) => break c,
            Err(e) => {
                let desistir = e == Falha::Senha;
                ao(Resposta::Fora(e));
                if desistir {
                    return;
                }
            }
        }
        let ate = Instant::now() + NOVA_TENTATIVA;
        // O que foi pedido sem conexão não é feito mais tarde, de surpresa.
        while let Some(falta) = ate.checked_duration_since(Instant::now()) {
            if let Err(RecvTimeoutError::Disconnected) = fila.recv_timeout(falta) {
                return;
            }
        }
    };
    while fila.try_recv().is_ok() {}
    ao(Resposta::Pronta(Box::new(Pronta {
        ficha: c.ficha().unwrap_or_default(),
        ptz: c.tem_ptz(),
        imagem: c.imagem().unwrap_or_default(),
        taxa: c.taxa().unwrap_or_default(),
    })));
    if c.tem_ptz() {
        listar(&c, ao);
    }
    if c.tem_avisos() {
        let (c, fim, ao) = (c.clone(), Arc::clone(fim), Arc::clone(ao));
        thread::spawn(move || vigiar(&c, &fim, &ao));
    }

    let mut indo: Option<(f32, f32, Instant)> = None;
    let mut proxima = None;
    loop {
        let mut o = match (proxima.take(), indo) {
            (Some(o), _) => Ok(o),
            (None, Some((.., ate))) => fila.recv_timeout(ate.saturating_duration_since(Instant::now())),
            (None, None) => fila.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        // A câmera demora a responder: dos movimentos que se juntaram na fila, só o último importa.
        while let Ok(Ordem::Mover(..)) = o
            && let Ok(n) = fila.try_recv()
        {
            if matches!(n, Ordem::Mover(..)) {
                o = Ok(n);
            } else {
                proxima = Some(n);
                break;
            }
        }
        let r = match o {
            Ok(Ordem::Mover(x, y, prazo)) => {
                let igual = indo.is_some_and(|i| (i.0, i.1) == (x, y));
                indo = Some((x, y, Instant::now() + prazo));
                if igual { Ok(()) } else { c.mover(x, y) }
            }
            Ok(Ordem::Parar) | Err(RecvTimeoutError::Timeout) => match indo.take() {
                Some(_) => parar(&c),
                None => Ok(()),
            },
            Err(RecvTimeoutError::Disconnected) => {
                if indo.is_some() {
                    _ = parar(&c);
                }
                return;
            }
            Ok(Ordem::Ir(id)) => c.ir(&id),
            Ok(Ordem::Salvar(nome)) => mudou(&c, c.salvar(&nome), "Posição salva.", ao),
            Ok(Ordem::Apagar(id)) => mudou(&c, c.apagar(&id), "Posição apagada.", ao),
            Ok(Ordem::Imagem(i)) => c.por_imagem(&i),
            Ok(Ordem::Taxa(kbps)) => trocar_taxa(&c, kbps, ao),
            Ok(Ordem::Reiniciar) => c.reiniciar().map(|()| {
                ao(Resposta::Feito(
                    "A câmera está reiniciando. A imagem volta em cerca de um minuto.",
                ))
            }),
        };
        if let Err(e) = r {
            ao(Resposta::Falhou(e));
        }
    }
}

/// Parar é o único comando que não pode se perder.
fn parar(c: &Cliente) -> Resultado<()> {
    c.parar().or_else(|_| c.parar())
}

fn listar(c: &Cliente, ao: &Ao) {
    if let Ok(v) = c.posicoes() {
        ao(Resposta::Posicoes(v));
    }
}

fn mudou(c: &Cliente, r: Resultado<()>, feito: &'static str, ao: &Ao) -> Resultado<()> {
    r?;
    listar(c, ao);
    ao(Resposta::Feito(feito));
    Ok(())
}

/// Confere o que ficou valendo: a própria MC510 diz sim e não troca.
fn trocar_taxa(c: &Cliente, kbps: u32, ao: &Ao) -> Resultado<()> {
    c.por_taxa(kbps)?;
    // Uma câmera lenta pode levar um instante para mostrar o valor novo.
    for _ in 0..3 {
        let agora = c.taxa()?;
        if agora.is_some_and(|a| (a.valor - f64::from(kbps)).abs() <= 1.0) {
            ao(Resposta::Taxa(agora));
            ao(Resposta::Feito("Taxa de vídeo trocada na câmera."));
            return Ok(());
        }
        thread::sleep(Duration::from_millis(600));
    }
    ao(Resposta::TaxaFixa);
    Ok(())
}

fn vigiar(c: &Cliente, fim: &AtomicBool, ao: &Ao) {
    let mut desde: Option<Instant> = None;
    let mudar = |desde: &mut Option<Instant>, ligado: bool, pessoa: bool| {
        if ligado != desde.is_some() || pessoa {
            ao(Resposta::Movimento(ligado, pessoa));
        }
        *desde = ligado.then(Instant::now);
    };
    while !fim.load(Relaxed) {
        let r = c.assinar().and_then(|a| {
            // A assinatura vale dez minutos; é refeita antes disso.
            let ate = Instant::now() + Duration::from_secs(540);
            while !fim.load(Relaxed) && Instant::now() < ate {
                let comeco = Instant::now();
                let v = c.avisos(&a)?;
                for s in &v {
                    mudar(&mut desde, s.ligado, s.pessoa && s.ligado);
                }
                if desde.is_some_and(|t| t.elapsed() > MOVIMENTO_ESQUECIDO) {
                    mudar(&mut desde, false, false);
                }
                // Há câmeras que respondem na hora, em vez de esperar.
                if v.is_empty() && comeco.elapsed() < Duration::from_millis(500) {
                    thread::sleep(Duration::from_secs(1));
                }
            }
            Ok(())
        });
        match r {
            Ok(()) => {}
            Err(Falha::Senha) => return,
            Err(_) => {
                if desde.is_some() {
                    mudar(&mut desde, false, false);
                }
                thread::sleep(NOVA_TENTATIVA);
            }
        }
    }
}
