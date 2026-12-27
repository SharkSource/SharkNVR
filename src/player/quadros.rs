//! O que os cabeçalhos H.264 e HEVC dizem da imagem.

use super::Codec;

const INICIO: [u8; 4] = [0, 0, 0, 1];

/// Unidades H.264/HEVC entre os códigos de início.
pub fn unidades(b: &[u8]) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let mut comeco = None;
    let mut i = 0;
    while i + 2 < b.len() {
        if b[i + 2] > 1 {
            i += 3;
        } else if b[i..i + 3] == [0, 0, 1] {
            v.extend(comeco.map(|c| &b[c..i]));
            i += 3;
            comeco = Some(i);
        } else {
            i += 1;
        }
    }
    v.extend(comeco.map(|c| &b[c..]));
    for u in &mut v {
        // Zeros de enchimento antes do próximo código de início.
        let n = u.iter().rposition(|x| *x != 0).map_or(0, |p| p + 1);
        *u = &u[..n];
    }
    v.retain(|u| !u.is_empty());
    v
}

/// Tipo da unidade.
fn tipo(codec: Codec, u: &[u8]) -> u8 {
    if codec == Codec::Hevc {
        u[0] >> 1 & 63
    } else {
        u[0] & 31
    }
}

/// Cabeçalhos do vídeo que vieram dentro deste quadro.
pub fn cabecalhos(codec: Codec, dados: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    match codec {
        Codec::H264 | Codec::Hevc => {
            for u in unidades(dados) {
                let t = tipo(codec, u);
                if matches!((codec, t), (Codec::H264, 7 | 8) | (Codec::Hevc, 32..=34)) {
                    v.extend(INICIO);
                    v.extend(u);
                }
            }
        }
        _ => {}
    }
    v
}

/// O que o cabeçalho diz da imagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Medida {
    pub largura: u32,
    pub altura: u32,
    /// Formato de cor e bits por ponto, menos 8.
    cor: (u8, u8, u8),
}

struct Bits<'a> {
    b: &'a [u8],
    p: usize,
}

impl Bits<'_> {
    fn um(&mut self) -> Option<u32> {
        let v = self.b.get(self.p / 8)? >> (7 - self.p % 8) & 1;
        self.p += 1;
        Some(v.into())
    }

    fn n(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |a, _| Some(a << 1 | self.um()?))
    }

    /// Número sem sinal de tamanho variável (Exp-Golomb).
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.um()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.n(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let v = self.ue()?;
        Some(if v & 1 == 1 {
            (v / 2 + 1) as i32
        } else {
            -((v / 2) as i32)
        })
    }
}

/// Tira o byte 3 posto para o conteúdo não parecer um código de início.
fn sem_enchimento(u: &[u8]) -> Vec<u8> {
    let mut v: Vec<u8> = Vec::with_capacity(u.len());
    let mut zeros = 0;
    for &x in u {
        if zeros >= 2 && x == 3 {
            zeros = 0;
            continue;
        }
        zeros = if x == 0 { zeros + 1 } else { 0 };
        v.push(x);
    }
    v
}

pub fn medida(codec: Codec, config: &[u8]) -> Option<Medida> {
    let sps = |t: u8| {
        unidades(config)
            .into_iter()
            .find(|u| tipo(codec, u) == t)
            .map(sem_enchimento)
    };
    match codec {
        Codec::H264 => medida_h264(&sps(7)?),
        Codec::Hevc => medida_hevc(&sps(33)?),
        _ => None,
    }
    .filter(|m| m.largura > 0 && m.altura > 0)
}

fn medida_h264(sps: &[u8]) -> Option<Medida> {
    let perfil = *sps.get(1)?;
    let mut b = Bits { b: sps, p: 32 };
    b.ue()?;
    let mut cor = (1, 0, 0);
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&perfil) {
        cor.0 = b.ue()? as u8;
        if cor.0 == 3 {
            b.um()?;
        }
        cor.1 = b.ue()? as u8;
        cor.2 = b.ue()? as u8;
        b.um()?;
        if b.um()? == 1 {
            for i in 0..if cor.0 == 3 { 12 } else { 8 } {
                if b.um()? == 0 {
                    continue;
                }
                let (mut ultimo, mut proximo) = (8, 8);
                for _ in 0..if i < 6 { 16 } else { 64 } {
                    if proximo != 0 {
                        proximo = (ultimo + b.se()?).rem_euclid(256);
                    }
                    if proximo != 0 {
                        ultimo = proximo;
                    }
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => _ = b.ue()?,
        1 => {
            b.um()?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?;
    b.um()?;
    let largura = (b.ue()? + 1).checked_mul(16)?;
    let mapas = b.ue()? + 1;
    let quadros = b.um()?;
    if quadros == 0 {
        b.um()?;
    }
    b.um()?;
    let altura = mapas.checked_mul(16 * (2 - quadros))?;
    let mut corte = [0; 4];
    if b.um()? == 1 {
        for c in &mut corte {
            *c = b.ue()?;
        }
    }
    let x = if matches!(cor.0, 1 | 2) { 2 } else { 1 };
    let y = if cor.0 == 1 { 2 } else { 1 } * (2 - quadros);
    Some(Medida {
        largura: largura.checked_sub(corte[0].checked_add(corte[1])?.checked_mul(x)?)?,
        altura: altura.checked_sub(corte[2].checked_add(corte[3])?.checked_mul(y)?)?,
        cor,
    })
}

fn medida_hevc(sps: &[u8]) -> Option<Medida> {
    let camadas = usize::from(sps.get(2)? >> 1 & 7);
    // Perfil geral: 12 bytes depois do cabeçalho de 2 e do primeiro byte.
    let mut b = Bits { b: sps, p: 15 * 8 };
    if camadas > 0 {
        let mut extra = 0;
        for i in 0..8 {
            let (perfil, nivel) = (b.um()?, b.um()?);
            if i < camadas {
                extra += perfil as usize * 88 + nivel as usize * 8;
            }
        }
        b.p += extra;
    }
    b.ue()?;
    let cor = b.ue()? as u8;
    if cor == 3 {
        b.um()?;
    }
    let (mut largura, mut altura) = (b.ue()?, b.ue()?);
    if b.um()? == 1 {
        let x = if matches!(cor, 1 | 2) { 2 } else { 1 };
        let y = if cor == 1 { 2 } else { 1 };
        largura = largura.checked_sub(b.ue()?.checked_add(b.ue()?)?.checked_mul(x)?)?;
        altura = altura.checked_sub(b.ue()?.checked_add(b.ue()?)?.checked_mul(y)?)?;
    }
    Some(Medida {
        largura,
        altura,
        cor: (cor, b.ue()? as u8, b.ue()? as u8),
    })
}

/// O decodificador passa de um para o outro sem recomeçar.
pub fn mesma_imagem(codec: Codec, a: &[u8], b: &[u8]) -> bool {
    a == b || medida(codec, a) == medida(codec, b)
}

/// Os cabeçalhos no formato que o MKV pede: `avcC` ou `hvcC`.
pub fn privado(codec: Codec, config: &[u8]) -> Option<Vec<u8>> {
    let por_tipo = |t: u8| -> Vec<&[u8]> {
        let mut v = unidades(config);
        v.retain(|u| tipo(codec, u) == t);
        v.dedup();
        v
    };
    let lista = |v: &mut Vec<u8>, us: &[&[u8]]| {
        for u in us {
            v.extend((u.len() as u16).to_be_bytes());
            v.extend(*u);
        }
    };
    match codec {
        Codec::H264 => {
            let (sps, pps) = (por_tipo(7), por_tipo(8));
            let s = sps.first()?.get(1..4)?;
            pps.first()?;
            let mut v = vec![1, s[0], s[1], s[2], 0xFF, 0xE0 | sps.len().min(31) as u8];
            lista(&mut v, &sps[..sps.len().min(31)]);
            v.push(pps.len().min(255) as u8);
            lista(&mut v, &pps[..pps.len().min(255)]);
            if ![66, 77, 88].contains(&s[0]) {
                let m = medida(codec, config)?;
                v.extend([0xFC | m.cor.0, 0xF8 | m.cor.1, 0xF8 | m.cor.2, 0]);
            }
            Some(v)
        }
        Codec::Hevc => {
            let grupos = [32, 33, 34].map(|t| (t, por_tipo(t)));
            if grupos.iter().any(|g| g.1.is_empty()) {
                return None;
            }
            let sps = sem_enchimento(grupos[1].1[0]);
            let m = medida(codec, config)?;
            let mut v = vec![1];
            v.extend(sps.get(3..15)?);
            v.extend([0xF0, 0, 0xFC, 0xFC | m.cor.0, 0xF8 | m.cor.1, 0xF8 | m.cor.2, 0, 0]);
            v.push(((sps[2] >> 1 & 7) + 1) << 3 | (sps[2] & 1) << 2 | 3);
            v.push(3);
            for (t, us) in &grupos {
                v.push(0x80 | t);
                v.extend((us.len() as u16).to_be_bytes());
                lista(&mut v, us);
            }
            Some(v)
        }
        _ => None,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn medida_da_camera() {
        // Os vídeos da câmera simulada têm as medidas das duas qualidades da MC510.
        for (b, medidas) in [
            (&include_bytes!("../../tests/simulada/alta.h264")[..], (2304, 1296)),
            (&include_bytes!("../../tests/simulada/baixa.h264")[..], (640, 360)),
        ] {
            let c = cabecalhos(Codec::H264, &b[..200]);
            let m = medida(Codec::H264, &c).unwrap();
            assert_eq!((m.largura, m.altura), medidas);
            assert_eq!(privado(Codec::H264, &c).unwrap()[0], 1);
        }
        assert_eq!(medida(Codec::H264, &[0, 0, 1, 0x67]), None);
    }
}
