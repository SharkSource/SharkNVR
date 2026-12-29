#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)] // o executável se chama SharkNVR

mod cor;
mod roda;
mod sistema;
mod ui;

fn main() -> windows_core::Result<()> {
    if nucleo::atualizacao::comecar() {
        return Ok(());
    }
    if !sistema::unico() {
        return Ok(());
    }
    nucleo::atualizacao::vigiar();
    ui::abrir()
}
