//! Abre duas câmeras simuladas, para usar o app sem as de verdade: `cargo run --example simulada`.

use nucleo::simulada::{self, Modelo};
use std::{thread::sleep, time::Duration};

const MODELO: Modelo = Modelo {
    marca: "SharkNVR",
    modelo: "Simulada",
    alta: include_bytes!("../tests/simulada/alta.h264"),
    baixa: include_bytes!("../tests/simulada/baixa.h264"),
    movimento: None,
    som: true,
};

fn main() {
    let v = [(12020, 10554), (12021, 10555)].map(|(o, r)| {
        println!(
            "127.0.0.1:{o}:{r}  usuário {}  senha {}",
            simulada::USUARIO,
            simulada::SENHA
        );
        simulada::Simulada::abrir(o, r, MODELO).expect("portas em uso")
    });
    let (mut i, mut vistos) = (0, [0; 2]);
    loop {
        i += 1;
        sleep(Duration::from_secs(1));
        for (n, s) in v.iter().enumerate() {
            let mut e = s.estado.lock().unwrap();
            // Movimento por 6 segundos a cada 30, em uma e depois na outra.
            e.movimento = (i + 15 * n) % 30 < 6;
            for p in &e.pedidos[vistos[n]..] {
                println!("{} {p}", n + 1);
            }
            vistos[n] = e.pedidos.len();
        }
    }
}
