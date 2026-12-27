//! Procura câmeras na rede: pergunta a todas de uma vez (WS-Discovery) e, como o Wi-Fi costuma barrar esse
//! pedido, confere também a porta das câmeras Mercusys em cada endereço da rede de casa.

use crate::{onvif, trancar};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use std::{env, thread};

pub const PORTA_ONVIF: u16 = 2020;
const PRAZO: Duration = Duration::from_millis(900);
const JUNTAS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Achada {
    pub host: String,
    /// O modelo, quando a câmera diz.
    pub nome: String,
}

/// Os endereços deste computador em redes de casa ou de escritório. VPNs como o Tailscale ficam de fora.
fn meus() -> Vec<Ipv4Addr> {
    let nome = env::var("COMPUTERNAME").unwrap_or_default();
    let v = (nome.as_str(), 0).to_socket_addrs().into_iter().flatten();
    let mut v: Vec<Ipv4Addr> = v
        .filter_map(|e| match e.ip() {
            IpAddr::V4(i) if i.is_private() => Some(i),
            _ => None,
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Bloqueia por uns três segundos.
pub fn procurar() -> Vec<Achada> {
    let achadas = Mutex::new(BTreeMap::<Ipv4Addr, String>::new());
    let meus = meus();
    thread::scope(|s| {
        for &eu in &meus {
            let achadas = &achadas;
            s.spawn(move || {
                for (ip, nome) in perguntar(eu).unwrap_or_default() {
                    trancar(achadas).insert(ip, nome);
                }
            });
        }
        let vizinhos: Vec<Ipv4Addr> = meus.iter().flat_map(|&eu| vizinhos(eu)).collect();
        let proximo = AtomicU32::new(0);
        let conferir = || {
            while let Some(&ip) = vizinhos.get(proximo.fetch_add(1, Relaxed) as usize) {
                let e = SocketAddr::from((ip, PORTA_ONVIF));
                if TcpStream::connect_timeout(&e, PRAZO).is_ok() && onvif::responde(&ip.to_string(), PORTA_ONVIF) {
                    trancar(&achadas).entry(ip).or_default();
                }
            }
        };
        thread::scope(|s| {
            for _ in 0..JUNTAS {
                s.spawn(conferir);
            }
        });
    });
    let v = achadas.into_inner().unwrap_or_else(|e| e.into_inner());
    v.into_iter()
        .map(|(ip, nome)| Achada {
            host: ip.to_string(),
            nome,
        })
        .collect()
}

/// Os outros 253 endereços da mesma faixa.
fn vizinhos(eu: Ipv4Addr) -> impl Iterator<Item = Ipv4Addr> {
    let [a, b, c, d] = eu.octets();
    (1..255)
        .filter(move |&x| x != d)
        .map(move |x| Ipv4Addr::new(a, b, c, x))
}

fn perguntar(eu: Ipv4Addr) -> std::io::Result<Vec<(Ipv4Addr, String)>> {
    let mut n = [0u8; 16];
    getrandom::fill(&mut n).map_err(|e| std::io::Error::other(e.to_string()))?;
    let id = u128::from_ne_bytes(n);
    let pergunta = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><e:Envelope xmlns:e=\"http://www.w3.org/2003/05/soap-envelope\" \
         xmlns:w=\"http://schemas.xmlsoap.org/ws/2004/08/addressing\" \
         xmlns:d=\"http://schemas.xmlsoap.org/ws/2005/04/discovery\" \
         xmlns:dn=\"http://www.onvif.org/ver10/network/wsdl\"><e:Header><w:MessageID>uuid:{id:032x}</w:MessageID>\
         <w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To>\
         <w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe>\
         <d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"
    );
    let s = UdpSocket::bind((eu, 0))?;
    for _ in 0..2 {
        s.send_to(pergunta.as_bytes(), (Ipv4Addr::new(239, 255, 255, 250), 3702))?;
    }
    let fim = Instant::now() + Duration::from_millis(2500);
    let (mut v, mut b) = (Vec::new(), vec![0; 65_536]);
    while let Some(falta) = fim.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        s.set_read_timeout(Some(falta))?;
        match s.recv_from(&mut b) {
            Ok((n, SocketAddr::V4(de))) => {
                if let Some(nome) = modelo(&String::from_utf8_lossy(&b[..n])) {
                    v.push((*de.ip(), nome));
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(v)
}

/// O nome que a câmera anuncia; `None` se a resposta não for de uma câmera.
fn modelo(xml: &str) -> Option<String> {
    let d = roxmltree::Document::parse(xml).ok()?;
    let marcas = d.descendants().find(|n| n.tag_name().name() == "Scopes")?.text()?;
    let de = |tipo: &str| {
        marcas
            .split_whitespace()
            .find_map(|m| m.strip_prefix("onvif://www.onvif.org/")?.strip_prefix(tipo))
            .map(|n| n.replace("%20", " "))
    };
    Some(de("name/").or_else(|| de("hardware/")).unwrap_or_default())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_anunciado() {
        let x = "<a><Scopes>onvif://www.onvif.org/type/ptz onvif://www.onvif.org/hardware/MC510 \
                 onvif://www.onvif.org/name/MERCUSYS%20MC510</Scopes></a>";
        assert_eq!(modelo(x).as_deref(), Some("MERCUSYS MC510"));
        assert_eq!(modelo("<a><Scopes/></a>"), None);
        assert_eq!(modelo("lixo"), None);
    }

    #[test]
    fn vizinhos_sem_mim() {
        let v: Vec<_> = vizinhos(Ipv4Addr::new(192, 168, 0, 7)).collect();
        assert_eq!(v.len(), 253);
        assert!(!v.contains(&Ipv4Addr::new(192, 168, 0, 7)));
    }
}
