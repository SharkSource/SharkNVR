//! Refaz os PNG e o `.ico` a partir dos SVG: `cargo run --example icone`.
//!
//! Até 32 px entra `sharknvr-mini.svg`, com menos detalhes; dele sai também o PNG mostrado na janela.

use resvg::{tiny_skia, usvg};
use std::fs;

const TAMANHOS: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

fn main() {
    let grande = ler("assets/sharknvr.svg");
    let mini = ler("assets/sharknvr-mini.svg");
    let imagens: Vec<Vec<u8>> = TAMANHOS
        .iter()
        .map(|&n| png(if n <= 32 { &mini } else { &grande }, n))
        .collect();
    fs::write("assets/sharknvr.png", imagens.last().unwrap()).unwrap();
    fs::write("assets/sharknvr-mini.png", png(&mini, 64)).unwrap();

    let mut ico = vec![0, 0, 1, 0, TAMANHOS.len() as u8, 0];
    let mut onde = 6 + 16 * TAMANHOS.len();
    for (n, b) in TAMANHOS.iter().zip(&imagens) {
        // 256 é escrito como 0, que é o que sobra no byte.
        ico.extend([*n as u8, *n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((b.len() as u32).to_le_bytes());
        ico.extend((onde as u32).to_le_bytes());
        onde += b.len();
    }
    ico.extend(imagens.concat());
    fs::write("assets/sharknvr.ico", ico).unwrap();
}

fn ler(svg: &str) -> usvg::Tree {
    usvg::Tree::from_data(
        &fs::read(svg).unwrap(),
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .unwrap()
}

fn png(desenho: &usvg::Tree, n: u32) -> Vec<u8> {
    let mut t = tiny_skia::Pixmap::new(n, n).unwrap();
    let e = n as f32 / 256.0;
    resvg::render(desenho, tiny_skia::Transform::from_scale(e, e), &mut t.as_mut());
    t.encode_png().unwrap()
}
