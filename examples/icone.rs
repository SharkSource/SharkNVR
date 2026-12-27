//! Refaz `assets/sharknvr.png` e `.ico` a partir do SVG: `cargo run --example icone`.

use resvg::{tiny_skia, usvg};
use std::fs;

const TAMANHOS: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

fn main() {
    let svg = fs::read("assets/sharknvr.svg").unwrap();
    let desenho = usvg::Tree::from_data(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    let png = |n: u32| {
        let mut t = tiny_skia::Pixmap::new(n, n).unwrap();
        let e = n as f32 / 256.0;
        resvg::render(&desenho, tiny_skia::Transform::from_scale(e, e), &mut t.as_mut());
        t.encode_png().unwrap()
    };
    let imagens: Vec<Vec<u8>> = TAMANHOS.iter().map(|&n| png(n)).collect();
    fs::write("assets/sharknvr.png", imagens.last().unwrap()).unwrap();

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
