//! Uma câmera de mentira, com as respostas ONVIF e RTSP que o app usa. É a câmera de demonstração, para quem
//! ainda não tem uma, e a dos testes. Só atende este computador.

use crate::onvif::Acesso;
use crate::relogio::{Data, agora};
use base64::{Engine, prelude::BASE64_STANDARD};
use md5::Md5;
use sha1::{Digest, Sha1};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const USUARIO: &str = "casa";
pub const SENHA: &str = "segredo & <123>";
const REINO: &str = "IP Camera";
const QUADROS: u32 = 15;

/// O que muda entre a câmera de demonstração e a dos testes.
#[derive(Clone, Copy)]
pub struct Modelo {
    pub marca: &'static str,
    pub modelo: &'static str,
    pub alta: &'static [u8],
    pub baixa: &'static [u8],
    /// Os quadros do vídeo em que algo se move, para o aviso de movimento.
    pub movimento: Option<(usize, usize)>,
    pub som: bool,
}

const DEMONSTRACAO: Modelo = Modelo {
    marca: "SharkNVR",
    modelo: "Demonstração",
    alta: include_bytes!("demonstracao/alta.h264"),
    baixa: include_bytes!("demonstracao/baixa.h264"),
    movimento: Some((90, 180)),
    som: false,
};

/// Liga a câmera de demonstração, uma vez por processo, nas portas que o Windows escolher.
pub fn demonstracao() -> io::Result<Acesso> {
    static ABERTA: OnceLock<Simulada> = OnceLock::new();
    if let Some(s) = ABERTA.get() {
        return Ok(s.acesso());
    }
    let s = Simulada::abrir(0, 0, DEMONSTRACAO)?;
    Ok(ABERTA.get_or_init(|| s).acesso())
}

#[derive(Default)]
pub struct Estado {
    /// O que foi pedido, na ordem.
    pub pedidos: Vec<String>,
    pub posicoes: Vec<(u32, String)>,
    pub brilho: f64,
    /// Em kbps.
    pub taxa: u32,
    /// Aceita o pedido e não troca a taxa, como algumas câmeras.
    pub teimosa: bool,
    pub movimento: bool,
    avisado: bool,
    /// Conexões RTSP abertas.
    pub conexoes: usize,
    pub recusas: usize,
    /// Derruba o vídeo.
    pub derrubar: bool,
}

#[derive(Clone)]
pub struct Simulada {
    pub estado: Arc<Mutex<Estado>>,
    pub onvif: u16,
    pub rtsp: u16,
    modelo: Modelo,
}

impl Simulada {
    /// Portas zero: as que o Windows escolher.
    pub fn abrir(onvif: u16, rtsp: u16, modelo: Modelo) -> io::Result<Self> {
        let (o, r) = (
            TcpListener::bind(("127.0.0.1", onvif))?,
            TcpListener::bind(("127.0.0.1", rtsp))?,
        );
        let s = Self {
            estado: Arc::new(Mutex::new(Estado {
                posicoes: vec![(1, "Portão".into()), (2, "Quintal".into())],
                brilho: 50.0,
                taxa: 819,
                ..Default::default()
            })),
            onvif: o.local_addr()?.port(),
            rtsp: r.local_addr()?.port(),
            modelo,
        };
        let c = s.clone();
        thread::spawn(move || {
            for f in o.incoming().flatten() {
                let c = c.clone();
                thread::spawn(move || _ = c.http(f));
            }
        });
        let c = s.clone();
        thread::spawn(move || {
            for f in r.incoming().flatten() {
                let c = c.clone();
                thread::spawn(move || {
                    c.estado().conexoes += 1;
                    _ = c.video(f);
                    c.estado().conexoes -= 1;
                });
            }
        });
        Ok(s)
    }

    fn estado(&self) -> MutexGuard<'_, Estado> {
        crate::trancar(&self.estado)
    }

    pub fn acesso(&self) -> Acesso {
        Acesso {
            host: "127.0.0.1".into(),
            porta_onvif: self.onvif,
            porta_rtsp: self.rtsp,
            usuario: USUARIO.into(),
            senha: SENHA.into(),
        }
    }

    // ONVIF.

    fn http(&self, f: TcpStream) -> io::Result<()> {
        let mut l = BufReader::new(f.try_clone()?);
        let (_, cabecalhos) = pedido(&mut l)?;
        let n = campo(&cabecalhos, "content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        // Qualquer programa deste computador pode chamar esta porta.
        if n > 64 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut corpo = vec![0; n];
        l.read_exact(&mut corpo)?;
        let (status, r) = self
            .responder(&String::from_utf8_lossy(&corpo))
            .unwrap_or(("400 Bad Request", "<SOAP-ENV:Fault/>".into()));
        let r = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><SOAP-ENV:Envelope \
             xmlns:SOAP-ENV=\"http://www.w3.org/2003/05/soap-envelope\" xmlns:tt=\"http://www.onvif.org/ver10/schema\" \
             xmlns:ter=\"http://www.onvif.org/ver10/error\" xmlns:tds=\"http://www.onvif.org/ver10/device/wsdl\" \
             xmlns:x=\"urn:x\"><SOAP-ENV:Body>{r}</SOAP-ENV:Body></SOAP-ENV:Envelope>"
        );
        let mut f = f;
        write!(
            f,
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/soap+xml; charset=utf-8\r\n\
             Content-Length: {}\r\n\r\n{r}",
            r.len()
        )
    }

    /// `None` para um pedido que não faz sentido.
    fn responder(&self, xml: &str) -> Option<(&'static str, String)> {
        const CERTO: &str = "200 OK";
        let d = roxmltree::Document::parse(xml).ok()?;
        let achar = |nome: &str| d.descendants().find(|n| n.tag_name().name() == nome);
        let texto = |nome: &str| achar(nome).and_then(|n| n.text()).unwrap_or_default().to_string();
        let corpo = achar("Body")?;
        let nome = corpo.children().find(|n| n.is_element())?.tag_name().name().to_string();
        let onde = format!("http://10.9.9.9:{}/onvif/service", self.onvif);
        match nome.as_str() {
            "GetSystemDateAndTime" => {
                // Dez minutos adiantada: quem não acertar a hora é recusado.
                let h = Data::de_segundos(agora() + 600);
                return Some((
                    CERTO,
                    format!(
                        "<tds:GetSystemDateAndTimeResponse><tt:UTCDateTime><tt:Time><tt:Hour>{}</tt:Hour>\
                         <tt:Minute>{}</tt:Minute><tt:Second>{}</tt:Second></tt:Time><tt:Date><tt:Year>{}</tt:Year>\
                         <tt:Month>{}</tt:Month><tt:Day>{}</tt:Day></tt:Date></tt:UTCDateTime>\
                         </tds:GetSystemDateAndTimeResponse>",
                        h.hora, h.minuto, h.segundo, h.ano, h.mes, h.dia
                    ),
                ));
            }
            "GetCapabilities" => {
                let s = |n: &str| format!("<tt:{n}><tt:XAddr>{onde}</tt:XAddr></tt:{n}>");
                let v = ["Device", "Events", "Imaging", "Media", "PTZ"].map(s).concat();
                return Some((CERTO, format!("<tds:Capabilities>{v}</tds:Capabilities>")));
            }
            _ => {}
        }
        let unico = BASE64_STANDARD.decode(texto("Nonce")).unwrap_or_default();
        let criado = texto("Created");
        let mut h = Sha1::new();
        h.update(&unico);
        h.update(&criado);
        h.update(SENHA);
        let agora = agora() + 600;
        let perto = (agora - 30..agora + 30).any(|s| Data::de_segundos(s).iso() == criado);
        if !perto || texto("Username") != USUARIO || texto("Password") != BASE64_STANDARD.encode(h.finalize()) {
            self.estado().recusas += 1;
            return Some((
                "400 Bad Request",
                "<SOAP-ENV:Fault><SOAP-ENV:Code><SOAP-ENV:Value>SOAP-ENV:Sender</SOAP-ENV:Value><SOAP-ENV:Subcode>\
                 <SOAP-ENV:Value>ter:NotAuthorized</SOAP-ENV:Value></SOAP-ENV:Subcode></SOAP-ENV:Code>\
                 <SOAP-ENV:Reason><SOAP-ENV:Text>Authority failure</SOAP-ENV:Text></SOAP-ENV:Reason></SOAP-ENV:Fault>"
                    .into(),
            ));
        }
        if nome == "PullMessages" {
            return Some((CERTO, self.avisos()));
        }
        let mut e = self.estado();
        let mut detalhe = String::new();
        let r = match nome.as_str() {
            "GetDeviceInformation" => format!(
                "<x:Manufacturer>{}</x:Manufacturer><x:Model>{}</x:Model>\
                 <x:FirmwareVersion>1.0.0 Simulada</x:FirmwareVersion><x:SerialNumber>0000</x:SerialNumber>",
                self.modelo.marca, self.modelo.modelo
            ),
            "GetProfiles" => "<x:Profiles token=\"profile_1\"><tt:VideoSourceConfiguration token=\"vsconf\">\
                <tt:SourceToken>raw_vs1</tt:SourceToken></tt:VideoSourceConfiguration>\
                <tt:VideoEncoderConfiguration token=\"main\"/></x:Profiles>\
                <x:Profiles token=\"profile_2\"/>"
                .to_string(),
            "GetPresets" => e
                .posicoes
                .iter()
                .map(|(i, n)| (i, n.replace('&', "&amp;").replace('<', "&lt;")))
                .map(|(i, n)| format!("<x:Preset token=\"{i}\"><tt:Name>{n}</tt:Name></x:Preset>"))
                .collect(),
            "ContinuousMove" => {
                let p = achar("PanTilt")?;
                detalhe = format!(" {} {}", p.attribute("x")?, p.attribute("y")?);
                String::new()
            }
            "SetPreset" => {
                let i = e.posicoes.iter().map(|p| p.0).max().unwrap_or(0) + 1;
                e.posicoes.push((i, texto("PresetName")));
                format!("<x:PresetToken>{i}</x:PresetToken>")
            }
            "GotoPreset" | "RemovePreset" => {
                let i = texto("PresetToken");
                detalhe = format!(" {i}");
                if nome == "RemovePreset" {
                    e.posicoes.retain(|p| p.0.to_string() != i);
                }
                String::new()
            }
            "GetImagingSettings" => format!(
                "<tt:Brightness>{}</tt:Brightness><tt:Contrast>50</tt:Contrast>",
                e.brilho
            ),
            "GetOptions" => ["Brightness", "Contrast"]
                .map(|n| format!("<tt:{n}><tt:Min>0</tt:Min><tt:Max>100</tt:Max></tt:{n}>"))
                .concat(),
            "SetImagingSettings" => {
                e.brilho = texto("Brightness").parse().ok()?;
                String::new()
            }
            "GetVideoEncoderConfiguration" => format!(
                "<x:Configuration token=\"main\"><tt:Name>VideoEncoder_1</tt:Name><tt:Encoding>H264</tt:Encoding>\
                 <tt:Resolution><tt:Width>2304</tt:Width><tt:Height>1296</tt:Height></tt:Resolution>\
                 <tt:Quality>5</tt:Quality><tt:RateControl><tt:FrameRateLimit>30</tt:FrameRateLimit>\
                 <tt:BitrateLimit>{}</tt:BitrateLimit></tt:RateControl></x:Configuration>",
                e.taxa
            ),
            "GetVideoEncoderConfigurationOptions" => "<x:Options><tt:Extension><tt:H264><tt:BitrateRange>\
                <tt:Min>256</tt:Min><tt:Max>2048</tt:Max></tt:BitrateRange></tt:H264></tt:Extension></x:Options>"
                .to_string(),
            "SetVideoEncoderConfiguration" => {
                // O que não é a taxa tem de voltar como estava.
                if (texto("Width"), texto("FrameRateLimit")) != ("2304".into(), "30".into())
                    || achar("Configuration")?.attribute("token") != Some("main")
                {
                    return None;
                }
                let pedida = texto("BitrateLimit").parse().ok()?;
                if !e.teimosa {
                    e.taxa = pedida;
                }
                detalhe = format!(" {pedida}");
                String::new()
            }
            "CreatePullPointSubscription" => {
                format!("<x:SubscriptionReference><x:Address>{onde}</x:Address></x:SubscriptionReference>")
            }
            _ => String::new(),
        };
        e.pedidos.push(format!("{nome}{detalhe}"));
        Some((CERTO, format!("<x:{nome}Response>{r}</x:{nome}Response>")))
    }

    fn avisos(&self) -> String {
        let ate = Instant::now() + Duration::from_secs(5);
        loop {
            let mut e = self.estado();
            if e.movimento != e.avisado {
                e.avisado = e.movimento;
                return format!(
                    "<x:PullMessagesResponse><tt:Data><tt:SimpleItem Name=\"IsMotion\" Value=\"{}\"/></tt:Data>\
                     </x:PullMessagesResponse>",
                    e.movimento
                );
            }
            drop(e);
            if Instant::now() > ate {
                return "<x:PullMessagesResponse/>".into();
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    // RTSP.

    fn video(&self, f: TcpStream) -> io::Result<()> {
        let mut l = BufReader::new(f.try_clone()?);
        let mut f = f;
        let unico = "29eecfc6cd0f2b8cb9f254c5c2e6b6cf";
        let mut alta = true;
        loop {
            let (linha, cabecalhos) = pedido(&mut l)?;
            let mut p = linha.split(' ');
            let (metodo, url) = (p.next().unwrap_or_default(), p.next().unwrap_or_default());
            let cseq = campo(&cabecalhos, "cseq").unwrap_or_default().to_string();
            let mut responder =
                |status: &str, extra: &str| write!(f, "RTSP/1.0 {status}\r\nCSeq: {cseq}\r\n{extra}\r\n");
            if metodo == "OPTIONS" {
                responder("200 OK", "Public: OPTIONS, DESCRIBE, SETUP, TEARDOWN, PLAY\r\n")?;
                continue;
            }
            if !autorizado(campo(&cabecalhos, "authorization"), metodo, unico) {
                if campo(&cabecalhos, "authorization").is_some() {
                    self.estado().recusas += 1;
                }
                responder(
                    "401 Unauthorized",
                    &format!(
                        "WWW-Authenticate: Basic realm=\"{REINO}\"\r\n\
                         WWW-Authenticate: Digest realm=\"{REINO}\", nonce=\"{unico}\"\r\n"
                    ),
                )?;
                continue;
            }
            match metodo {
                "DESCRIBE" => {
                    alta = url.contains("stream1");
                    let sdp = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=SharkNVR\r\n\
                               t=0 0\r\nm=video 0 RTP/AVP 96\r\nc=IN IP4 0.0.0.0\r\na=control:track1\r\n\
                               a=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1\r\nm=audio 0 RTP/AVP 8\r\n\
                               a=rtpmap:8 PCMA/8000\r\na=control:track2\r\n";
                    let tipo = "Content-Type: application/sdp\r\n";
                    write!(
                        f,
                        "RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{tipo}Content-Base: {url}/\r\nContent-Length: {}\r\n\r\n{sdp}",
                        sdp.len()
                    )?;
                }
                "SETUP" => {
                    let c = if url.ends_with("track1") { "0-1" } else { "2-3" };
                    responder(
                        "200 OK",
                        &format!("Transport: RTP/AVP/TCP;unicast;interleaved={c}\r\nSession: ABCD1234;timeout=60\r\n"),
                    )?;
                }
                "PLAY" => {
                    responder("200 OK", "Session: ABCD1234;timeout=60\r\nRange: npt=0-\r\n")?;
                    return self.transmitir(f, l, alta);
                }
                _ => responder("200 OK", "Session: ABCD1234\r\n")?,
            }
        }
    }

    fn transmitir(&self, mut f: TcpStream, l: BufReader<TcpStream>, alta: bool) -> io::Result<()> {
        let quadros = quadros(if alta { self.modelo.alta } else { self.modelo.baixa });
        // Durante o vídeo, só importa o pedido para encerrar.
        let saida = f.try_clone()?;
        thread::spawn(move || {
            let (mut l, mut b) = (l, [0; 512]);
            while let Ok(n) = l.read(&mut b)
                && n > 0
                && !b[..n].windows(8).any(|p| p == b"TEARDOWN")
            {}
            _ = saida.shutdown(std::net::Shutdown::Both);
        });
        let mut seq = [100u16, 200];
        let mut pacote = |f: &mut TcpStream, canal: usize, tipo: u8, fim: bool, tempo: u32, partes: &[&[u8]]| {
            let n: usize = 12 + partes.iter().map(|p| p.len()).sum::<usize>();
            let mut v = vec![
                b'$',
                canal as u8 * 2,
                (n >> 8) as u8,
                n as u8,
                0x80,
                tipo | u8::from(fim) << 7,
            ];
            v.extend(seq[canal].to_be_bytes());
            v.extend(tempo.to_be_bytes());
            v.extend((0x1234 + canal as u32).to_be_bytes());
            partes.iter().for_each(|p| v.extend(*p));
            seq[canal] = seq[canal].wrapping_add(1);
            f.write_all(&v)
        };
        let comeco = Instant::now();
        for i in 0u32.. {
            {
                let mut e = self.estado();
                if std::mem::take(&mut e.derrubar) {
                    return f.shutdown(std::net::Shutdown::Both);
                }
                if let Some((de, ate)) = self.modelo.movimento {
                    e.movimento = (de..ate).contains(&(i as usize % quadros.len()));
                }
            }
            let marca = 90_000 / QUADROS * i;
            let q = &quadros[i as usize % quadros.len()];
            for (j, u) in q.iter().enumerate() {
                let fim = j + 1 == q.len();
                if u.len() <= 1400 {
                    pacote(&mut f, 0, 96, fim, marca, &[u])?;
                    continue;
                }
                // FU-A: a unidade grande vai em pedaços.
                let total = u[1..].chunks(1400).count();
                for (k, p) in u[1..].chunks(1400).enumerate() {
                    let (primeiro, ultimo) = (k == 0, k + 1 == total);
                    let fu = [
                        u[0] & 0x60 | 28,
                        u[0] & 31 | u8::from(primeiro) << 7 | u8::from(ultimo) << 6,
                    ];
                    pacote(&mut f, 0, 96, fim && ultimo, marca, &[&fu, p])?;
                }
            }
            // Um tom baixo de 400 Hz, em lei A, ou silêncio.
            let n = 8000 / QUADROS;
            let som: Vec<u8> = (0..n)
                .map(|k| {
                    if !self.modelo.som {
                        0xD5
                    } else if ((i * n + k) / 10).is_multiple_of(2) {
                        0xC5
                    } else {
                        0x45
                    }
                })
                .collect();
            pacote(&mut f, 1, 8, false, i * n, &[&som])?;
            let hora = Duration::from_secs_f64(f64::from(i + 1) / f64::from(QUADROS));
            thread::sleep(hora.saturating_sub(comeco.elapsed()));
        }
        Ok(())
    }
}

fn pedido(l: &mut impl BufRead) -> io::Result<(String, Vec<String>)> {
    let mut v = Vec::new();
    loop {
        let mut s = String::new();
        if l.by_ref().take(8193).read_line(&mut s)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        // Sem fim, um pedido encheria a memória.
        if s.len() > 8192 || v.len() > 100 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let s = s.trim_end().to_string();
        if s.is_empty() {
            if v.is_empty() {
                continue;
            }
            return Ok((v.remove(0), v));
        }
        v.push(s);
    }
}

fn campo<'a>(v: &'a [String], nome: &str) -> Option<&'a str> {
    v.iter()
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| n.eq_ignore_ascii_case(nome))
        .map(|(_, t)| t.trim())
}

fn autorizado(a: Option<&str>, metodo: &str, unico: &str) -> bool {
    let Some(a) = a.and_then(|a| a.strip_prefix("Digest ")) else {
        return false;
    };
    let de = |nome: &str| {
        a.split(',')
            .filter_map(|p| p.trim().split_once('='))
            .find(|p| p.0 == nome)
            .map_or("", |p| p.1.trim_matches('"'))
    };
    let md5 = |t: String| Md5::digest(t).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let (h1, h2) = (
        md5(format!("{USUARIO}:{REINO}:{SENHA}")),
        md5(format!("{metodo}:{}", de("uri"))),
    );
    de("username") == USUARIO && de("response") == md5(format!("{h1}:{unico}:{h2}"))
}

/// As unidades de cada quadro; os cabeçalhos vão com o quadro que vem depois deles.
fn quadros(b: &[u8]) -> Vec<Vec<&[u8]>> {
    let mut inicios: Vec<usize> = (0..b.len() - 3).filter(|&i| b[i..i + 3] == [0, 0, 1]).collect();
    inicios.push(b.len());
    let (mut v, mut atual) = (Vec::new(), Vec::new());
    for p in inicios.windows(2) {
        let mut u = &b[p[0] + 3..p[1].min(b.len())];
        while let Some((0, resto)) = u.split_last().map(|(x, r)| (*x, r)) {
            u = resto;
        }
        atual.push(u);
        if matches!(u[0] & 31, 1 | 5) {
            v.push(std::mem::take(&mut atual));
        }
    }
    v
}
