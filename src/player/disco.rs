//! Decide o que vai para o disco: o que o usuário mandou gravar e os trechos com movimento.
//!
//! São dois arquivos independentes, porque só os de movimento são apagados quando o espaço acaba.

use super::gravador::Gravador;
use super::sessao::Aviso;
use super::{Pacote, SEGUNDO, Tempo};
use crate::gravacoes::{self, Tipo};
use crate::relogio::Data;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::HSTRING;

/// Quanto gravar de antes do movimento.
const ANTES: Tempo = 5 * SEGUNDO;
/// E depois que ele para.
const DEPOIS: Duration = Duration::from_secs(10);
/// Movimento sem fim é dividido em arquivos deste tamanho.
const MAIOR_TRECHO: Tempo = 600 * SEGUNDO;
/// Sem nenhum quadro-chave, a memória não cresce para sempre.
const MAIOR_ESPERA: usize = 4000;
/// O que a gravação sempre deixa livre: com o disco cheio, o Windows e os outros programas param.
const SOBRA: u64 = 1024 * 1024 * 1024;
/// De quanto em quanto tempo o espaço é conferido.
const CONFERIR: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opcoes {
    pub pasta: PathBuf,
    /// Da câmera. Vai no arquivo, para duas gravando juntas não disputarem o mesmo.
    pub nome: String,
    pub movimento: bool,
    /// Em bytes, para os trechos com movimento.
    pub limite: u64,
}

impl Opcoes {
    /// O caminho de um arquivo que começa agora, sem a extensão.
    pub(super) fn arquivo(&self, tipo: Tipo) -> PathBuf {
        let nome = format!("{} {}", Data::local().arquivo(), self.nome);
        tipo.pasta(&self.pasta).join(nome.trim_end())
    }
}

pub(super) enum Ordem {
    Pacote(Arc<Pacote>),
    /// A conexão acabou: os tempos do próximo pacote recomeçam.
    Caiu,
    Manual(bool),
    Movimento(bool),
    Opcoes(Opcoes),
}

struct Disco<F> {
    opcoes: Opcoes,
    /// Os últimos segundos, sempre a partir de um quadro-chave.
    antes: VecDeque<Arc<Pacote>>,
    /// O que o usuário quer; o arquivo é reaberto quando a câmera volta.
    quer: bool,
    manual: Option<Gravador>,
    movendo: bool,
    parou: Option<Instant>,
    automatica: Option<Gravador>,
    avisado: (bool, bool),
    /// Quanto há livre na pasta; os testes põem outro valor.
    livre: fn(&Path) -> u64,
    conferido: Instant,
    ao: F,
}

fn espaco_livre(pasta: &Path) -> u64 {
    // A pasta das gravações só é criada na primeira; antes disso, vale o disco da que existe.
    let existe = pasta.ancestors().find(|p| p.exists()).unwrap_or(pasta);
    let mut livre = 0;
    // SAFETY: o texto e o número vivem durante a chamada.
    match unsafe { GetDiskFreeSpaceExW(&HSTRING::from(existe), Some(&mut livre), None, None) } {
        Ok(()) => livre,
        Err(_) => u64::MAX,
    }
}

pub(super) fn gravar(fila: &Receiver<Ordem>, opcoes: Opcoes, ao: impl Fn(Aviso)) {
    let mut d = Disco {
        opcoes,
        antes: VecDeque::new(),
        quer: false,
        manual: None,
        movendo: false,
        parou: None,
        automatica: None,
        avisado: (false, false),
        livre: espaco_livre,
        conferido: Instant::now(),
        ao,
    };
    loop {
        match fila.recv_timeout(Duration::from_secs(1)) {
            Ok(o) => d.receber(o),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        d.acertar();
    }
    d.fechar_manual();
    d.fechar_automatica();
}

impl<F: Fn(Aviso)> Disco<F> {
    fn receber(&mut self, o: Ordem) {
        match o {
            Ordem::Pacote(p) => self.pacote(&p),
            Ordem::Caiu => {
                self.antes.clear();
                self.fechar_manual();
                self.fechar_automatica();
            }
            Ordem::Manual(sim) => {
                self.quer = sim;
                if !sim {
                    self.fechar_manual();
                }
            }
            Ordem::Movimento(sim) => {
                if self.movendo && !sim {
                    self.parou = Some(Instant::now());
                }
                self.movendo = sim;
            }
            Ordem::Opcoes(o) => self.opcoes = o,
        }
    }

    fn pacote(&mut self, p: &Arc<Pacote>) {
        self.antes.push_back(Arc::clone(p));
        if self.antes.len() > MAIOR_ESPERA {
            self.antes.clear();
        }
        if p.chave && p.trilha.codec.eh_video() {
            while let Some(i) = self.segunda_chave()
                && self.antes[i].pts <= p.pts - ANTES
            {
                self.antes.drain(..i);
            }
        }
        for manual in [true, false] {
            let g = if manual { &mut self.manual } else { &mut self.automatica };
            if let Some(Err(e)) = g.as_mut().map(|g| g.receber(p)) {
                self.falhou(manual, &e);
            }
        }
    }

    fn eh_chave(p: &Pacote) -> bool {
        p.chave && p.trilha.codec.eh_video()
    }

    fn segunda_chave(&self) -> Option<usize> {
        (1..self.antes.len()).find(|&i| Self::eh_chave(&self.antes[i]))
    }

    /// Fecha o que está sendo gravado antes de o disco encher: sem lugar para o índice, o arquivo ficaria ruim.
    fn conferir_espaco(&mut self) {
        let gravando = self.manual.is_some() || self.automatica.is_some();
        if !gravando || self.conferido.elapsed() < CONFERIR {
            return;
        }
        self.conferido = Instant::now();
        if (self.livre)(&self.opcoes.pasta) >= SOBRA {
            return;
        }
        for manual in [true, false] {
            if if manual { &self.manual } else { &self.automatica }.is_some() {
                self.falhou(manual, &cheio());
            }
        }
    }

    /// Abre e fecha os arquivos conforme o momento.
    fn acertar(&mut self) {
        self.conferir_espaco();
        if self.quer && self.manual.is_none() {
            // Do quadro-chave mais recente: começa na hora do clique, ou bem pouco antes.
            if let Some(i) = self.antes.iter().rposition(|p| Self::eh_chave(p)) {
                self.manual = self.abrir(true, i);
                self.quer = self.manual.is_some();
            }
        }
        let ativo = self.opcoes.movimento && (self.movendo || self.parou.is_some_and(|t| t.elapsed() < DEPOIS));
        let cheio = self.automatica.as_ref().is_some_and(|g| g.dura > MAIOR_TRECHO);
        if self.automatica.is_some() && (!ativo || cheio) {
            self.fechar_automatica();
            // O próximo trecho não repete o fim deste.
            if cheio && let Some(i) = self.antes.iter().rposition(|p| Self::eh_chave(p)) {
                self.antes.drain(..i);
            }
        } else if self.automatica.is_none()
            && ativo
            && self.movendo
            && let Some(i) = self.antes.iter().position(|p| Self::eh_chave(p))
        {
            self.automatica = self.abrir(false, i);
            // Com o disco cheio, só tenta de novo no próximo movimento.
            self.movendo = self.automatica.is_some();
        }
        let agora = (self.manual.is_some(), self.automatica.is_some());
        if agora != self.avisado {
            self.avisado = agora;
            (self.ao)(Aviso::Gravando {
                manual: agora.0,
                movimento: agora.1,
            });
        }
    }

    fn abrir(&self, manual: bool, de: usize) -> Option<Gravador> {
        let tipo = if manual { Tipo::Manual } else { Tipo::Movimento };
        let mut g = Gravador::novo(self.opcoes.arquivo(tipo));
        let r = if (self.livre)(&self.opcoes.pasta) < SOBRA {
            Err(cheio())
        } else {
            self.antes.iter().skip(de).try_for_each(|p| g.receber(p))
        };
        match r {
            Ok(()) => Some(g),
            Err(e) => {
                (self.ao)(Aviso::Falha(format!("Não foi possível gravar: {e}")));
                None
            }
        }
    }

    fn falhou(&mut self, manual: bool, e: &io::Error) {
        (self.ao)(Aviso::Falha(format!("A gravação parou: {e}")));
        if manual {
            self.quer = false;
            self.fechar_manual();
        } else {
            self.movendo = false;
            self.parou = None;
            self.fechar_automatica();
        }
    }

    fn fechar_manual(&mut self) {
        if let Some(mut g) = self.manual.take() {
            match g.terminar() {
                Ok(()) => {
                    if let Some(p) = g.caminho.take() {
                        (self.ao)(Aviso::Salvou(p));
                    }
                }
                Err(e) => (self.ao)(Aviso::Falha(format!("A gravação pode ter ficado incompleta: {e}"))),
            }
        }
    }

    fn fechar_automatica(&mut self) {
        if let Some(mut g) = self.automatica.take() {
            _ = g.terminar();
            gravacoes::limpar(&self.opcoes.pasta, self.opcoes.limite);
        }
    }
}

fn cheio() -> io::Error {
    io::Error::other("o disco está quase cheio")
}

#[cfg(test)]
mod testes {
    use super::super::{Codec, Trilha};
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    fn pacotes(segundos: i64) -> Vec<Arc<Pacote>> {
        let v = &include_bytes!("../../tests/simulada/baixa.h264")[..200];
        let chave = super::super::quadros::cabecalhos(Codec::H264, v);
        let trilha = |id, codec| {
            Arc::new(Trilha {
                id,
                codec,
                config: Vec::new(),
                largura: 0,
                altura: 0,
                taxa: 8000,
                canais: 1,
            })
        };
        let (video, som) = (trilha(0, Codec::H264), trilha(1, Codec::Pcm));
        let mut r = Vec::new();
        for i in 0..segundos * 10 {
            let eh = i % 20 == 0;
            let mut dados = if eh { chave.clone() } else { Vec::new() };
            dados.extend([0, 0, 1, if eh { 0x65 } else { 0x41 }, 0x88, 1]);
            let pts = i * SEGUNDO / 10;
            r.push(Arc::new(Pacote {
                trilha: Arc::clone(&video),
                pts,
                chave: eh,
                dados,
            }));
            r.push(Arc::new(Pacote {
                trilha: Arc::clone(&som),
                pts,
                chave: true,
                dados: vec![0; 1600],
            }));
        }
        r
    }

    fn quantos(p: &Path) -> usize {
        fs::read_dir(p).map_or(0, |d| d.count())
    }

    #[test]
    fn manual_e_movimento_sao_separados() {
        let pasta = std::env::temp_dir().join(format!("sharknvr-disco-{}", std::process::id()));
        let avisos = RefCell::new(Vec::new());
        let mut d = Disco {
            opcoes: Opcoes {
                pasta: pasta.clone(),
                nome: "Sala".into(),
                movimento: true,
                limite: u64::MAX,
            },
            antes: VecDeque::new(),
            quer: false,
            manual: None,
            movendo: false,
            parou: None,
            automatica: None,
            avisado: (false, false),
            livre: |_| u64::MAX,
            conferido: Instant::now(),
            ao: |a| avisos.borrow_mut().push(a),
        };
        for p in pacotes(20) {
            d.receber(Ordem::Pacote(p));
            d.acertar();
        }
        // Guarda ao menos os 5 segundos de antes, e pouco mais que isso.
        let guardado = d.antes.back().unwrap().pts - d.antes[0].pts;
        assert!((ANTES..ANTES + 3 * SEGUNDO).contains(&guardado), "{guardado}");
        assert!(d.antes[0].chave && !pasta.exists());

        d.receber(Ordem::Movimento(true));
        d.acertar();
        d.receber(Ordem::Manual(true));
        d.acertar();
        assert!(d.automatica.as_ref().unwrap().dura >= ANTES);
        assert!(d.manual.is_some());
        d.receber(Ordem::Manual(false));
        d.acertar();
        // O movimento parou, mas os segundos de depois ainda são gravados.
        d.receber(Ordem::Movimento(false));
        d.acertar();
        assert!(d.automatica.is_some() && d.manual.is_none());
        d.receber(Ordem::Caiu);
        d.parou = None;
        d.acertar();
        for t in [Tipo::Manual, Tipo::Movimento] {
            assert_eq!(quantos(&t.pasta(&pasta)), 1, "{t:?}");
        }
        let a = avisos.borrow();
        assert_eq!(a.iter().filter(|a| matches!(a, Aviso::Salvou(_))).count(), 1);
        assert!(matches!(
            a.last(),
            Some(Aviso::Gravando {
                manual: false,
                movimento: false
            })
        ));
        fs::remove_dir_all(pasta).unwrap();
    }

    #[test]
    fn para_antes_de_encher_o_disco() {
        let pasta = std::env::temp_dir().join(format!("sharknvr-cheio-{}", std::process::id()));
        let avisos = RefCell::new(Vec::new());
        let mut d = Disco {
            opcoes: Opcoes {
                pasta: pasta.clone(),
                nome: "Sala".into(),
                movimento: true,
                limite: u64::MAX,
            },
            antes: VecDeque::new(),
            quer: true,
            manual: None,
            movendo: false,
            parou: None,
            automatica: None,
            avisado: (false, false),
            livre: |_| SOBRA,
            conferido: Instant::now(),
            ao: |a| avisos.borrow_mut().push(a),
        };
        for p in pacotes(8) {
            d.receber(Ordem::Pacote(p));
            d.acertar();
        }
        assert!(d.manual.is_some());
        d.livre = |_| SOBRA - 1;
        d.conferido -= CONFERIR;
        d.acertar();
        assert!(d.manual.is_none() && !d.quer);
        // O que já tinha sido gravado fica, e nada novo começa.
        assert_eq!(quantos(&Tipo::Manual.pasta(&pasta)), 1);
        d.receber(Ordem::Movimento(true));
        d.acertar();
        assert!(d.automatica.is_none() && !d.movendo);
        let falhas = avisos.borrow().iter().filter(|a| matches!(a, Aviso::Falha(_))).count();
        assert_eq!(falhas, 2);
        fs::remove_dir_all(pasta).unwrap();
    }

    #[test]
    fn desligado_nao_grava_movimento() {
        let pasta = std::env::temp_dir().join(format!("sharknvr-desligado-{}", std::process::id()));
        let (envia, recebe) = std::sync::mpsc::channel();
        for p in pacotes(8) {
            envia.send(Ordem::Pacote(p)).unwrap();
            envia.send(Ordem::Movimento(true)).unwrap();
        }
        drop(envia);
        let opcoes = Opcoes {
            nome: String::new(),
            pasta: pasta.clone(),
            movimento: false,
            limite: 0,
        };
        gravar(&recebe, opcoes, |a| panic!("{a:?}"));
        assert!(!pasta.exists());
    }
}
