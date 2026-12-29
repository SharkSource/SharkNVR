//! O que não depende da interface: comandos da câmera, vídeo, gravação e escolhas do usuário.

pub mod achar;
pub mod atualizacao;
pub mod controle;
pub mod dados;
pub mod gravacoes;
pub mod onvif;
pub mod player;
pub mod relogio;
pub mod simulada;

use std::io;
use std::sync::{Mutex, MutexGuard};

/// Tranca mesmo que outra thread tenha quebrado com a trava na mão: melhor seguir do que cair junto.
pub fn trancar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Por que a rede falhou, para o usuário: o texto do Windows e o das bibliotecas não ajudam.
pub(crate) fn em_palavras(e: &io::Error) -> &'static str {
    use io::ErrorKind::{
        ConnectionAborted, ConnectionRefused, ConnectionReset, HostUnreachable, NetworkUnreachable, TimedOut,
        UnexpectedEof,
    };
    // Os códigos do Windows para um nome que não existe ou não pôde ser consultado.
    if matches!(e.raw_os_error(), Some(11001..=11004)) {
        return "endereço não encontrado";
    }
    match e.kind() {
        ConnectionRefused => "a conexão foi recusada",
        ConnectionReset | ConnectionAborted | UnexpectedEof => "a conexão caiu",
        TimedOut => "tempo esgotado",
        HostUnreachable | NetworkUnreachable => "não há caminho até a câmera",
        _ => "falha de rede",
    }
}
