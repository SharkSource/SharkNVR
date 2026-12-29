//! Os comandos da câmera, em ONVIF Profile S: mover, posições salvas, imagem e avisos de movimento.
//!
//! É o único caminho oficial da Mercusys para outros programas. A senha nunca vai pela rede: segue um
//! resumo dela com a hora, e por isso o relógio da câmera é lido antes.

use crate::relogio::{self, Data};
use base64::{Engine, prelude::BASE64_STANDARD};
use roxmltree::{Document, Node};
use sha1::{Digest, Sha1};
use std::fmt;
use std::time::Duration;

#[derive(Clone, PartialEq, Eq)]
pub struct Acesso {
    pub host: String,
    pub porta_onvif: u16,
    pub porta_rtsp: u16,
    pub usuario: String,
    pub senha: String,
}

/// Sem a senha, para ela não parar em um registro.
impl fmt::Debug for Acesso {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}@{}:{}/{}",
            self.usuario, self.host, self.porta_onvif, self.porta_rtsp
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Falha {
    /// A câmera não respondeu; vale tentar de novo.
    SemResposta(String),
    /// Usuário ou senha recusados. Não insista: várias recusas seguidas bloqueiam a câmera.
    Senha,
    /// A câmera entendeu e não aceitou.
    Recusou(String),
}

impl fmt::Display for Falha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SemResposta(t) => write!(f, "a câmera não respondeu ({t})"),
            Self::Senha => write!(f, "a câmera recusou o usuário ou a senha"),
            Self::Recusou(t) => write!(f, "a câmera recusou o pedido: {t}"),
        }
    }
}

pub type Resultado<T> = Result<T, Falha>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ficha {
    pub marca: String,
    pub modelo: String,
    pub versao: String,
    pub serie: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posicao {
    pub id: String,
    pub nome: String,
}

/// Um ajuste da imagem, com os limites que a câmera diz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ajuste {
    pub valor: f64,
    pub minimo: f64,
    pub maximo: f64,
}

/// Na ordem de `NOMES_DA_IMAGEM`; falta o que a câmera não tem.
pub type Imagem = [Option<Ajuste>; 4];
/// Os nomes no ONVIF.
const NOMES_DA_IMAGEM: [&str; 4] = ["Brightness", "ColorSaturation", "Contrast", "Sharpness"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sinal {
    pub ligado: bool,
    pub pessoa: bool,
}

const DISPOSITIVO: &str = "http://www.onvif.org/ver10/device/wsdl";
const MIDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
const PTZ: &str = "http://www.onvif.org/ver20/ptz/wsdl";
const IMAGEM: &str = "http://www.onvif.org/ver20/imaging/wsdl";
const EVENTOS: &str = "http://www.onvif.org/ver10/events/wsdl";
const SENHA: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest";
const BASE64: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary";

const PRAZO: Duration = Duration::from_secs(6);
/// Quanto a câmera segura o pedido de avisos quando nada acontece.
pub const ESPERA_DE_AVISOS: Duration = Duration::from_secs(5);
/// Uma resposta maior que isto não é da câmera.
const MAIOR_RESPOSTA: u64 = 1024 * 1024;

#[derive(Clone)]
pub struct Cliente {
    agente: ureq::Agent,
    acesso: Acesso,
    /// Segundos do relógio da câmera à frente do nosso.
    desvio: i64,
    servicos: Servicos,
    perfil: String,
    fonte: String,
    /// O que comprime o vídeo do perfil.
    codificador: String,
}

/// Porta e caminho de cada serviço; vazio quando a câmera não tem.
#[derive(Clone, Debug, Default)]
struct Servicos {
    midia: String,
    ptz: String,
    imagem: String,
    eventos: String,
}

fn escapar(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            c => s.push(c),
        }
    }
    s
}

fn achar<'a, 'i>(n: Node<'a, 'i>, nome: &str) -> Option<Node<'a, 'i>> {
    n.descendants().find(|x| x.tag_name().name() == nome)
}

fn texto(n: Node, nome: &str) -> String {
    achar(n, nome)
        .and_then(|x| x.text())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// `:porta/caminho` de um endereço. O nome do host é descartado: a senha só vai para a câmera que o
/// usuário escolheu, seja qual for o endereço que ela anuncie.
fn porta_e_caminho(url: &str) -> Option<String> {
    let r = url.trim().strip_prefix("http://")?;
    let (host, caminho) = r.split_once('/').unwrap_or((r, ""));
    let porta: u16 = match host.rsplit_once(':') {
        Some((_, p)) => p.parse().ok()?,
        None => 80,
    };
    Some(format!(":{porta}/{caminho}"))
}

/// Resumo pedido pelo WS-Security: SHA-1 do número único, da hora e da senha.
fn resumo(unico: &[u8], hora: &str, senha: &str) -> String {
    let mut h = Sha1::new();
    h.update(unico);
    h.update(hora);
    h.update(senha);
    BASE64_STANDARD.encode(h.finalize())
}

fn agente() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(PRAZO))
        .timeout_connect(Some(Duration::from_secs(4)))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}

/// Envia e devolve o XML da resposta, já sem os erros.
fn trocar(agente: &ureq::Agent, url: &str, cabecalho: &str, corpo: &str, prazo: Duration) -> Resultado<String> {
    let envelope = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\" \
         xmlns:a=\"http://www.w3.org/2005/08/addressing\"><s:Header>{cabecalho}</s:Header><s:Body>{corpo}</s:Body>\
         </s:Envelope>"
    );
    let sem = |e: ureq::Error| {
        Falha::SemResposta(match e {
            ureq::Error::Timeout(_) => "tempo esgotado".into(),
            ureq::Error::HostNotFound => "endereço não encontrado".into(),
            ureq::Error::Io(e) => crate::em_palavras(&e).into(),
            _ => "resposta inesperada".into(),
        })
    };
    let mut r = agente
        .post(url)
        .config()
        .timeout_global(Some(prazo))
        .build()
        .header("Content-Type", "application/soap+xml; charset=utf-8")
        .send(&envelope)
        .map_err(sem)?;
    let status = r.status().as_u16();
    let t = r
        .body_mut()
        .with_config()
        .limit(MAIOR_RESPOSTA)
        .read_to_string()
        .map_err(sem)?;
    if status == 401 {
        return Err(Falha::Senha);
    }
    match erro(&t) {
        Some(f) => Err(f),
        None if status >= 400 => Err(Falha::Recusou(format!("HTTP {status}"))),
        None => Ok(t),
    }
}

fn erro(xml: &str) -> Option<Falha> {
    let Ok(d) = Document::parse(xml) else {
        return Some(Falha::Recusou("resposta ilegível".into()));
    };
    let f = achar(d.root(), "Fault")?;
    let codigos: Vec<&str> = f
        .descendants()
        .filter(|n| n.tag_name().name() == "Value")
        .filter_map(|n| n.text())
        .collect();
    if codigos.iter().any(|c| c.trim().ends_with("NotAuthorized")) {
        return Some(Falha::Senha);
    }
    let motivo = texto(f, "Text");
    Some(Falha::Recusou(if motivo.is_empty() {
        codigos.last().map_or("sem explicação".into(), |c| c.trim().into())
    } else {
        motivo
    }))
}

fn hora_da_camera(xml: &str) -> Option<i64> {
    let d = Document::parse(xml).ok()?;
    let u = achar(d.root(), "UTCDateTime")?;
    let n = |nome| texto(u, nome).parse::<u32>().ok();
    Some(
        Data {
            ano: n("Year")?.into(),
            mes: n("Month")?,
            dia: n("Day")?,
            hora: n("Hour")?,
            minuto: n("Minute")?,
            segundo: n("Second")?,
        }
        .em_segundos(),
    )
}

/// Se há uma câmera ONVIF no endereço. Não usa senha.
pub fn responde(host: &str, porta: u16) -> bool {
    let url = format!("http://{host}:{porta}/onvif/device_service");
    let corpo = format!("<GetSystemDateAndTime xmlns=\"{DISPOSITIVO}\"/>");
    trocar(&agente(), &url, "", &corpo, PRAZO).is_ok_and(|x| x.contains("GetSystemDateAndTimeResponse"))
}

impl Cliente {
    pub fn conectar(acesso: &Acesso) -> Resultado<Self> {
        let mut c = Self {
            agente: agente(),
            acesso: acesso.clone(),
            desvio: 0,
            servicos: Servicos::default(),
            perfil: String::new(),
            fonte: String::new(),
            codificador: String::new(),
        };
        let base = format!(":{}/onvif/device_service", acesso.porta_onvif);
        let simples = |c: &Self, corpo: &str| trocar(&c.agente, &c.url(&base), "", corpo, PRAZO);
        let hora = simples(&c, &format!("<GetSystemDateAndTime xmlns=\"{DISPOSITIVO}\"/>"))?;
        c.desvio = hora_da_camera(&hora).map_or(0, |h| h - relogio::agora());

        // A MC510 responde isto sem senha; outras pedem.
        let corpo = format!("<GetCapabilities xmlns=\"{DISPOSITIVO}\"><Category>All</Category></GetCapabilities>");
        let x = match simples(&c, &corpo) {
            Err(Falha::Senha) => c.pedir(&base, &corpo)?,
            r => r?,
        };
        c.servicos = servicos(&x);
        if c.servicos.midia.is_empty() {
            c.servicos.midia.clone_from(&base);
        }
        let x = c.pedir(&c.servicos.midia, &format!("<GetProfiles xmlns=\"{MIDIA}\"/>"))?;
        (c.perfil, c.fonte, c.codificador) =
            perfil(&x).ok_or_else(|| Falha::Recusou("nenhum perfil de vídeo".into()))?;
        Ok(c)
    }

    fn url(&self, servico: &str) -> String {
        format!("http://{}{servico}", self.acesso.host)
    }

    fn seguranca(&self) -> Resultado<String> {
        let mut unico = [0u8; 16];
        getrandom::fill(&mut unico).map_err(|e| Falha::Recusou(e.to_string()))?;
        let hora = Data::de_segundos(relogio::agora() + self.desvio).iso();
        const WSSE: &str = "http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity";
        Ok(format!(
            "<o:Security s:mustUnderstand=\"1\" xmlns:o=\"{WSSE}-secext-1.0.xsd\" xmlns:u=\"{WSSE}-utility-1.0.xsd\">\
             <o:UsernameToken><o:Username>{}</o:Username><o:Password Type=\"{SENHA}\">{}</o:Password>\
             <o:Nonce EncodingType=\"{BASE64}\">{}</o:Nonce><u:Created>{hora}</u:Created></o:UsernameToken></o:Security>",
            escapar(&self.acesso.usuario),
            resumo(&unico, &hora, &self.acesso.senha),
            BASE64_STANDARD.encode(unico),
        ))
    }

    fn pedir(&self, servico: &str, corpo: &str) -> Resultado<String> {
        trocar(&self.agente, &self.url(servico), &self.seguranca()?, corpo, PRAZO)
    }

    /// Prende `corpo` ao serviço de movimento e ao perfil.
    fn ptz(&self, pedido: &str, corpo: &str) -> Resultado<String> {
        if !self.tem_ptz() {
            return Err(Falha::Recusou("esta câmera não se move".into()));
        }
        let perfil = escapar(&self.perfil);
        self.pedir(
            &self.servicos.ptz,
            &format!("<{pedido} xmlns=\"{PTZ}\"><ProfileToken>{perfil}</ProfileToken>{corpo}</{pedido}>"),
        )
    }

    pub fn tem_ptz(&self) -> bool {
        !self.servicos.ptz.is_empty()
    }

    pub fn tem_avisos(&self) -> bool {
        !self.servicos.eventos.is_empty()
    }

    pub fn ficha(&self) -> Resultado<Ficha> {
        let servico = format!(":{}/onvif/device_service", self.acesso.porta_onvif);
        let x = self.pedir(&servico, &format!("<GetDeviceInformation xmlns=\"{DISPOSITIVO}\"/>"))?;
        let d = ler(&x)?;
        // A Mercusys é da TP-Link, e as câmeras dela se apresentam com a marca da irmã: «Tapo MC510».
        let modelo = texto(d.root(), "Model");
        let modelo = modelo
            .strip_prefix("Tapo MC")
            .map_or(modelo.clone(), |n| format!("MC{n}"));
        let marca = if modelo.starts_with("MC") {
            "Mercusys".into()
        } else {
            texto(d.root(), "Manufacturer")
        };
        Ok(Ficha {
            marca,
            modelo,
            versao: texto(d.root(), "FirmwareVersion"),
            serie: texto(d.root(), "SerialNumber"),
        })
    }

    pub fn reiniciar(&self) -> Resultado<()> {
        let servico = format!(":{}/onvif/device_service", self.acesso.porta_onvif);
        self.pedir(&servico, &format!("<SystemReboot xmlns=\"{DISPOSITIVO}\"/>"))
            .map(drop)
    }

    // Movimento.

    /// Direita e cima são positivos; 1 é a velocidade máxima. Segue até `parar`.
    pub fn mover(&self, x: f32, y: f32) -> Resultado<()> {
        let v = format!(
            "<Velocity><PanTilt xmlns=\"http://www.onvif.org/ver10/schema\" x=\"{:.2}\" y=\"{:.2}\"/></Velocity>",
            x.clamp(-1.0, 1.0),
            y.clamp(-1.0, 1.0)
        );
        self.ptz("ContinuousMove", &v).map(drop)
    }

    pub fn parar(&self) -> Resultado<()> {
        self.ptz("Stop", "").map(drop)
    }

    pub fn posicoes(&self) -> Resultado<Vec<Posicao>> {
        self.ptz("GetPresets", "").and_then(|x| posicoes(&x))
    }

    pub fn ir(&self, id: &str) -> Resultado<()> {
        self.ptz("GotoPreset", &format!("<PresetToken>{}</PresetToken>", escapar(id)))
            .map(drop)
    }

    /// Guarda onde a câmera está agora.
    pub fn salvar(&self, nome: &str) -> Resultado<()> {
        self.ptz("SetPreset", &format!("<PresetName>{}</PresetName>", escapar(nome)))
            .map(drop)
    }

    pub fn apagar(&self, id: &str) -> Resultado<()> {
        self.ptz("RemovePreset", &format!("<PresetToken>{}</PresetToken>", escapar(id)))
            .map(drop)
    }

    // Imagem.

    pub fn imagem(&self) -> Resultado<Imagem> {
        if self.servicos.imagem.is_empty() || self.fonte.is_empty() {
            return Ok(Imagem::default());
        }
        let pedir = |p: &str| {
            let fonte = escapar(&self.fonte);
            self.pedir(
                &self.servicos.imagem,
                &format!("<{p} xmlns=\"{IMAGEM}\"><VideoSourceToken>{fonte}</VideoSourceToken></{p}>"),
            )
        };
        ajustes(&pedir("GetImagingSettings")?, &pedir("GetOptions")?)
    }

    pub fn por_imagem(&self, i: &Imagem) -> Resultado<()> {
        let mut v = String::new();
        for (nome, a) in NOMES_DA_IMAGEM.iter().zip(i) {
            if let Some(a) = a {
                let valor = a.valor.clamp(a.minimo, a.maximo);
                v += &format!("<{nome} xmlns=\"http://www.onvif.org/ver10/schema\">{valor}</{nome}>");
            }
        }
        let corpo = format!(
            "<SetImagingSettings xmlns=\"{IMAGEM}\"><VideoSourceToken>{}</VideoSourceToken>\
             <ImagingSettings>{v}</ImagingSettings><ForcePersistence>true</ForcePersistence></SetImagingSettings>",
            escapar(&self.fonte)
        );
        self.pedir(&self.servicos.imagem, &corpo).map(drop)
    }

    // Taxa do vídeo.

    fn configuracao(&self) -> Resultado<String> {
        let codificador = escapar(&self.codificador);
        self.pedir(
            &self.servicos.midia,
            &format!(
                "<GetVideoEncoderConfiguration xmlns=\"{MIDIA}\"><ConfigurationToken>{codificador}</ConfigurationToken>\
                 </GetVideoEncoderConfiguration>"
            ),
        )
    }

    /// Quantos kbps o melhor vídeo pode usar, e os limites; nada se a câmera não deixa escolher.
    pub fn taxa(&self) -> Resultado<Option<Ajuste>> {
        if self.codificador.is_empty() {
            return Ok(None);
        }
        let limites = self.pedir(
            &self.servicos.midia,
            &format!(
                "<GetVideoEncoderConfigurationOptions xmlns=\"{MIDIA}\"><ProfileToken>{}</ProfileToken>\
                 </GetVideoEncoderConfigurationOptions>",
                escapar(&self.perfil)
            ),
        )?;
        taxa(&self.configuracao()?, &limites)
    }

    /// Só a taxa muda: o resto volta para a câmera como ela mesma disse.
    pub fn por_taxa(&self, kbps: u32) -> Resultado<()> {
        let x = self.configuracao()?;
        let d = ler(&x)?;
        let c = achar(d.root(), "Configuration").ok_or_else(|| Falha::Recusou("sem configuração de vídeo".into()))?;
        let mut corpo = format!("<SetVideoEncoderConfiguration xmlns=\"{MIDIA}\">");
        copiar(c, MIDIA, ("BitrateLimit", &kbps.to_string()), &mut corpo);
        corpo += "<ForcePersistence>true</ForcePersistence></SetVideoEncoderConfiguration>";
        self.pedir(&self.servicos.midia, &corpo).map(drop)
    }

    // Avisos.

    fn enderecado(&self, acao: &str, para: &str) -> Resultado<String> {
        let mut n = [0u8; 16];
        getrandom::fill(&mut n).map_err(|e| Falha::Recusou(e.to_string()))?;
        let h: String = n.iter().map(|b| format!("{b:02x}")).collect();
        let id = [&h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]].join("-");
        Ok(format!(
            "<a:Action>{acao}</a:Action><a:MessageID>urn:uuid:{id}</a:MessageID><a:To>{}</a:To>{}",
            escapar(para),
            self.seguranca()?
        ))
    }

    /// Pede para ser avisado; devolve onde buscar os avisos.
    pub fn assinar(&self) -> Resultado<String> {
        const ACAO: &str = "http://www.onvif.org/ver10/events/wsdl/EventPortType/CreatePullPointSubscriptionRequest";
        let url = self.url(&self.servicos.eventos);
        let corpo = format!(
            "<CreatePullPointSubscription xmlns=\"{EVENTOS}\"><InitialTerminationTime>PT600S</InitialTerminationTime>\
             </CreatePullPointSubscription>"
        );
        let x = trocar(&self.agente, &url, &self.enderecado(ACAO, &url)?, &corpo, PRAZO)?;
        let d = ler(&x)?;
        let referencia = achar(d.root(), "SubscriptionReference").unwrap_or(d.root());
        porta_e_caminho(&texto(referencia, "Address"))
            .ok_or_else(|| Falha::Recusou("sem endereço para os avisos".into()))
    }

    /// Espera até `ESPERA_DE_AVISOS` por novidades.
    pub fn avisos(&self, assinatura: &str) -> Resultado<Vec<Sinal>> {
        const ACAO: &str = "http://www.onvif.org/ver10/events/wsdl/PullPointSubscription/PullMessagesRequest";
        let url = self.url(assinatura);
        let corpo = format!(
            "<PullMessages xmlns=\"{EVENTOS}\"><Timeout>PT{}S</Timeout><MessageLimit>20</MessageLimit></PullMessages>",
            ESPERA_DE_AVISOS.as_secs()
        );
        let prazo = ESPERA_DE_AVISOS + PRAZO;
        trocar(&self.agente, &url, &self.enderecado(ACAO, &url)?, &corpo, prazo).and_then(|x| sinais(&x))
    }
}

fn ler(xml: &str) -> Resultado<Document<'_>> {
    Document::parse(xml).map_err(|_| Falha::Recusou("resposta ilegível".into()))
}

fn servicos(xml: &str) -> Servicos {
    let Ok(d) = Document::parse(xml) else {
        return Servicos::default();
    };
    let de = |nome| {
        achar(d.root(), nome)
            .and_then(|n| porta_e_caminho(&texto(n, "XAddr")))
            .unwrap_or_default()
    };
    Servicos {
        midia: de("Media"),
        ptz: de("PTZ"),
        imagem: de("Imaging"),
        eventos: de("Events"),
    }
}

/// O primeiro perfil, que é o de melhor imagem, a fonte de vídeo dele e o codificador.
fn perfil(xml: &str) -> Option<(String, String, String)> {
    let d = Document::parse(xml).ok()?;
    let p = achar(d.root(), "Profiles")?;
    let fonte = achar(p, "VideoSourceConfiguration").map_or(String::new(), |v| texto(v, "SourceToken"));
    let codificador = achar(p, "VideoEncoderConfiguration").and_then(|v| v.attribute("token"));
    Some((
        p.attribute("token")?.to_string(),
        fonte,
        codificador.unwrap_or_default().into(),
    ))
}

fn posicoes(xml: &str) -> Resultado<Vec<Posicao>> {
    let d = ler(xml)?;
    let v = d.descendants().filter(|n| n.tag_name().name() == "Preset");
    Ok(v.filter_map(|n| {
        let id = n.attribute("token")?.to_string();
        let nome = texto(n, "Name");
        Some(Posicao {
            nome: if nome.is_empty() {
                format!("Posição {id}")
            } else {
                nome
            },
            id,
        })
    })
    .collect())
}

fn ajustes(valores: &str, limites: &str) -> Resultado<Imagem> {
    let (v, l) = (ler(valores)?, ler(limites)?);
    Ok(NOMES_DA_IMAGEM.map(|nome| {
        let faixa = achar(l.root(), nome)?;
        let (minimo, maximo) = (texto(faixa, "Min").parse().ok()?, texto(faixa, "Max").parse().ok()?);
        let valor = texto(v.root(), nome).parse().ok()?;
        (minimo < maximo).then_some(Ajuste { valor, minimo, maximo })
    }))
}

fn taxa(configuracao: &str, limites: &str) -> Resultado<Option<Ajuste>> {
    let (c, l) = (ler(configuracao)?, ler(limites)?);
    let formato = texto(c.root(), "Encoding");
    let numero = |n, nome| texto(n, nome).parse::<f64>().ok();
    // Há uma faixa para cada formato de vídeo.
    let faixa = l
        .descendants()
        .find(|n| n.tag_name().name() == "BitrateRange" && n.parent().is_some_and(|p| p.tag_name().name() == formato));
    Ok(faixa.and_then(|f| {
        let (minimo, maximo) = (numero(f, "Min")?, numero(f, "Max")?);
        let valor = numero(c.root(), "BitrateLimit")?;
        (minimo < maximo).then_some(Ajuste { valor, minimo, maximo })
    }))
}

/// Escreve `n` de novo, com tudo o que tem dentro, trocando o texto de um dos elementos. `dentro_de` é o espaço
/// de nomes em volta.
fn copiar(n: Node, dentro_de: &str, troca: (&str, &str), s: &mut String) {
    if let Some(t) = n.text().filter(|_| n.is_text()) {
        *s += &escapar(t);
    }
    if !n.is_element() {
        return;
    }
    let (nome, espaco) = (n.tag_name().name(), n.tag_name().namespace().unwrap_or(dentro_de));
    *s += &format!("<{nome}");
    if espaco != dentro_de {
        *s += &format!(" xmlns=\"{}\"", escapar(espaco));
    }
    for a in n.attributes().filter(|a| a.namespace().is_none()) {
        *s += &format!(" {}=\"{}\"", a.name(), escapar(a.value()));
    }
    s.push('>');
    if nome == troca.0 {
        *s += &escapar(troca.1);
    } else {
        for f in n.children() {
            copiar(f, espaco, troca, s);
        }
    }
    *s += &format!("</{nome}>");
}

/// Só interessam os avisos de movimento e de pessoa.
fn sinais(xml: &str) -> Resultado<Vec<Sinal>> {
    let d = ler(xml)?;
    let itens = d.descendants().filter(|n| n.tag_name().name() == "SimpleItem");
    Ok(itens
        .filter_map(|n| {
            let pessoa = match n.attribute("Name")? {
                "IsMotion" => false,
                "IsPeople" => true,
                _ => return None,
            };
            let ligado = matches!(n.attribute("Value")?, "true" | "1");
            Some(Sinal { ligado, pessoa })
        })
        .collect())
}

#[cfg(test)]
mod testes {
    use super::*;

    const ENVELOPE: &str = "<s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\" \
        xmlns:tt=\"http://www.onvif.org/ver10/schema\" xmlns:ter=\"http://www.onvif.org/ver10/error\"><s:Body>";

    fn com(corpo: &str) -> String {
        format!("{ENVELOPE}{corpo}</s:Body></s:Envelope>")
    }

    #[test]
    fn resumo_da_senha() {
        // O exemplo do guia de programação do ONVIF.
        let unico = BASE64_STANDARD.decode("LKqI6G/AikKCQrN0zqZFlg==").unwrap();
        assert_eq!(
            resumo(&unico, "2010-09-16T07:50:45Z", "userpassword"),
            "tuOSpGlFlIXsozq4HFNeeGeFLEI="
        );
    }

    #[test]
    fn erros() {
        // Como a MC510 responde a uma senha errada, com HTTP 400.
        let senha = com(
            "<s:Fault><s:Code><s:Value>s:Sender</s:Value><s:Subcode><s:Value>ter:NotAuthorized</s:Value></s:Subcode>\
             </s:Code><s:Reason><s:Text>Authority failure</s:Text></s:Reason></s:Fault>",
        );
        assert_eq!(erro(&senha), Some(Falha::Senha));
        let outro = com("<s:Fault><s:Reason><s:Text>Too many presets</s:Text></s:Reason></s:Fault>");
        assert_eq!(erro(&outro), Some(Falha::Recusou("Too many presets".into())));
        assert_eq!(erro(&com("<Ok/>")), None);
        assert!(erro("<html>").is_some());
    }

    #[test]
    fn o_endereco_anunciado_nao_troca_o_host() {
        assert_eq!(
            porta_e_caminho("http://10.0.0.9:2020/onvif/service").as_deref(),
            Some(":2020/onvif/service")
        );
        assert_eq!(porta_e_caminho("http://camera/x").as_deref(), Some(":80/x"));
        assert_eq!(porta_e_caminho("http://a:2020@fora/x"), None);
        assert_eq!(porta_e_caminho(""), None);
    }

    #[test]
    fn posicoes_e_sinais() {
        let x = com("<Preset token=\"1\"><tt:Name>Port&#227;o</tt:Name></Preset><Preset token=\"2\"/>");
        let v = posicoes(&x).unwrap();
        assert_eq!((v[0].id.as_str(), v[0].nome.as_str()), ("1", "Portão"));
        assert_eq!(v[1].nome, "Posição 2");
        let x = com(
            "<tt:Data><tt:SimpleItem Name=\"IsMotion\" Value=\"true\"/><tt:SimpleItem Name=\"Rule\" Value=\"1\"/>\
             <tt:SimpleItem Name=\"IsPeople\" Value=\"false\"/></tt:Data>",
        );
        let certo = [(true, false), (false, true)].map(|(ligado, pessoa)| Sinal { ligado, pessoa });
        assert_eq!(sinais(&x).unwrap(), certo);
    }

    #[test]
    fn limites_da_imagem() {
        let v = com("<tt:Brightness>50</tt:Brightness><tt:Contrast>40</tt:Contrast>");
        let l = com("<tt:Brightness><tt:Min>0</tt:Min><tt:Max>100</tt:Max></tt:Brightness>\
             <tt:Contrast><tt:Min>0</tt:Min><tt:Max>0</tt:Max></tt:Contrast>");
        let i = ajustes(&v, &l).unwrap();
        assert_eq!(
            i[0],
            Some(Ajuste {
                valor: 50.0,
                minimo: 0.0,
                maximo: 100.0
            })
        );
        // Sem nada para escolher, o ajuste não aparece.
        assert_eq!(&i[1..], [None; 3]);
    }

    #[test]
    fn taxa_do_video() {
        let c = com(
            "<Configuration token=\"a&amp;b\"><tt:Name>V 1</tt:Name><tt:Encoding>H264</tt:Encoding>\
             <tt:RateControl><tt:FrameRateLimit>30</tt:FrameRateLimit><tt:BitrateLimit>819</tt:BitrateLimit>\
             </tt:RateControl></Configuration>",
        );
        let faixa =
            |min, max| format!("<tt:BitrateRange><tt:Min>{min}</tt:Min><tt:Max>{max}</tt:Max></tt:BitrateRange>");
        let l = com(&format!(
            "<tt:JPEG>{}</tt:JPEG><tt:H264><tt:GovLengthRange/></tt:H264><tt:Extension><tt:H264>{}</tt:H264></tt:Extension>",
            faixa(1, 9),
            faixa(256, 2048)
        ));
        let certo = Ajuste {
            valor: 819.0,
            minimo: 256.0,
            maximo: 2048.0,
        };
        assert_eq!(taxa(&c, &l).unwrap(), Some(certo));
        assert_eq!(taxa(&c, &com("<tt:H264/>")).unwrap(), None);
        let d = Document::parse(&c).unwrap();
        let mut s = String::new();
        copiar(
            achar(d.root(), "Configuration").unwrap(),
            "",
            ("BitrateLimit", "2048"),
            &mut s,
        );
        const TT: &str = " xmlns=\"http://www.onvif.org/ver10/schema\"";
        assert_eq!(
            s,
            format!(
                "<Configuration token=\"a&amp;b\"><Name{TT}>V 1</Name><Encoding{TT}>H264</Encoding><RateControl{TT}>\
                 <FrameRateLimit>30</FrameRateLimit><BitrateLimit>2048</BitrateLimit></RateControl></Configuration>"
            )
        );
    }

    #[test]
    fn textos_do_usuario_nao_viram_xml() {
        assert_eq!(escapar("<a>&\"b"), "&lt;a&gt;&amp;&quot;b");
    }
}
