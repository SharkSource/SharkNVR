//! O que não depende da interface: comandos da câmera, vídeo, gravação e escolhas do usuário.

pub mod achar;
pub mod controle;
pub mod dados;
pub mod gravacoes;
pub mod onvif;
pub mod player;
pub mod relogio;

use std::sync::{Mutex, MutexGuard};

/// Tranca mesmo que outra thread tenha quebrado com a trava na mão: melhor seguir do que cair junto.
pub fn trancar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
