//! Os arquivos gravados: onde ficam, quais existem e quais saem quando o espaço acaba.

use crate::relogio::Data;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Manual,
    Movimento,
    Foto,
}

impl Tipo {
    pub const TODOS: [Self; 3] = [Self::Manual, Self::Movimento, Self::Foto];

    pub fn pasta(self, base: &Path) -> PathBuf {
        base.join(match self {
            Self::Manual => "Gravações",
            Self::Movimento => "Movimento",
            Self::Foto => "Fotos",
        })
    }

    fn extensao(self) -> &'static str {
        if self == Self::Foto { "png" } else { "mkv" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arquivo {
    pub caminho: PathBuf,
    pub tipo: Tipo,
    pub quando: Data,
    /// O nome dela quando gravou; vazio nos arquivos da primeira versão.
    pub camera: String,
    pub bytes: u64,
    /// Em segundos. Zero nas fotos, e nas gravações que ainda não terminaram.
    pub dura: u32,
}

/// O tempo que o `Gravador` anotou no começo do arquivo.
fn duracao(caminho: &Path) -> Option<u32> {
    // O elemento Duration do Matroska, com os oito bytes do número em seguida.
    const MARCA: [u8; 10] = [0x44, 0x89, 1, 0, 0, 0, 0, 0, 0, 8];
    let mut b = Vec::new();
    fs::File::open(caminho).ok()?.take(4096).read_to_end(&mut b).ok()?;
    let i = b.windows(MARCA.len()).position(|x| x == MARCA)? + MARCA.len();
    let ms = f64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?);
    (ms > 0.0).then(|| (ms / 1000.0).round().max(1.0) as u32)
}

/// Só os arquivos com o nome que o app dá: os outros são do usuário e não são tocados.
fn de(base: &Path, tipo: Tipo) -> Vec<Arquivo> {
    let itens = fs::read_dir(tipo.pasta(base)).into_iter().flatten().flatten();
    itens
        .filter_map(|i| {
            let caminho = i.path();
            if caminho.extension()? != tipo.extensao() {
                return None;
            }
            let nome = caminho.file_stem()?.to_str()?;
            let quando = Data::do_arquivo(nome)?;
            let resto = nome.get(19..).unwrap_or_default();
            let camera = resto.split(" (parte ").next().unwrap_or_default().trim().to_string();
            let m = i.metadata().ok().filter(fs::Metadata::is_file)?;
            Some(Arquivo {
                caminho,
                tipo,
                quando,
                camera,
                bytes: m.len(),
                dura: 0,
            })
        })
        .collect()
}

/// Do mais novo para o mais antigo. O que já estava em `antes` não é aberto de novo.
pub fn listar(base: &Path, antes: &[Arquivo]) -> Vec<Arquivo> {
    let antes: HashMap<_, _> = antes.iter().map(|a| ((&a.caminho, a.bytes), a.dura)).collect();
    let mut v: Vec<Arquivo> = Tipo::TODOS.iter().flat_map(|&t| de(base, t)).collect();
    for a in v.iter_mut().filter(|a| a.tipo != Tipo::Foto) {
        a.dura = match antes.get(&(&a.caminho, a.bytes)) {
            Some(&d) if d > 0 => d,
            _ => duracao(&a.caminho).unwrap_or(0),
        };
    }
    v.sort_by(|a, b| (b.quando, &b.caminho).cmp(&(a.quando, &a.caminho)));
    v
}

/// Apaga os trechos com movimento mais antigos até caberem em `limite`. O mais novo sempre fica, e o que o
/// usuário mandou gravar nunca é apagado.
pub fn limpar(base: &Path, limite: u64) {
    let mut v = de(base, Tipo::Movimento);
    v.sort_by_key(|a| std::cmp::Reverse(a.quando));
    let mut total = 0;
    for (i, a) in v.iter().enumerate() {
        total += a.bytes;
        if i > 0 && total > limite {
            _ = fs::remove_file(&a.caminho);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_o_movimento_antigo_sai() {
        let base = std::env::temp_dir().join(format!("sharknvr-limpar-{}", std::process::id()));
        let por = |t: Tipo, nome: &str| {
            fs::create_dir_all(t.pasta(&base)).unwrap();
            fs::write(t.pasta(&base).join(nome), [0; 100]).unwrap();
        };
        for d in 1..=5 {
            por(Tipo::Movimento, &format!("2026-01-0{d} 10.00.00.mkv"));
        }
        por(Tipo::Movimento, "aniversário.mkv");
        por(Tipo::Movimento, "2020-01-01 10.00.00.txt");
        por(Tipo::Manual, "2020-01-01 10.00.00.mkv");
        por(Tipo::Foto, "2026-01-03 12.00.00 Rua v1.2 (parte 2).png");
        limpar(&base, 250);
        let v = listar(&base, &[]);
        assert_eq!([&v[0].camera, &v[2].camera], ["", "Rua v1.2"]);
        let nomes: Vec<_> = v.iter().map(|a| (a.tipo, a.quando.dia)).collect();
        assert_eq!(
            nomes,
            [
                (Tipo::Movimento, 5),
                (Tipo::Movimento, 4),
                (Tipo::Foto, 3),
                (Tipo::Manual, 1)
            ]
        );
        assert!(Tipo::Movimento.pasta(&base).join("aniversário.mkv").exists());
        assert!(Tipo::Movimento.pasta(&base).join("2020-01-01 10.00.00.txt").exists());
        limpar(&base, 0);
        assert_eq!(
            listar(&base, &[]).iter().filter(|a| a.tipo == Tipo::Movimento).count(),
            1
        );
        fs::remove_dir_all(base).unwrap();
    }
}
