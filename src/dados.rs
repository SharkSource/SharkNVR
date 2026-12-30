//! As escolhas do usuário, em `%LOCALAPPDATA%\SharkNVR`. A senha da câmera é cifrada pelo Windows e só abre
//! nesta conta, neste computador.

use crate::onvif::{Acesso, Posicao};
use crate::player::{Opcoes, Realce, Saida};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, thread};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tema {
    #[default]
    Sistema,
    Claro,
    Escuro,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cor {
    /// O azul do mar, dos apps Shark.
    #[default]
    Shark,
    Windows,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Camera {
    /// Vazio até o usuário escolher ou a câmera dizer o modelo.
    #[serde(default)]
    pub nome: String,
    pub host: String,
    pub usuario: String,
    /// Cifrada, em Base64.
    senha: String,
    #[serde(default = "porta_onvif")]
    pub porta_onvif: u16,
    #[serde(default = "porta_rtsp")]
    pub porta_rtsp: u16,
    /// Os nomes que o usuário deu às posições, pelo código de cada uma. Ficam aqui porque a câmera só troca o
    /// nome gravando por cima o lugar para onde está apontada agora.
    #[serde(default)]
    pub posicoes: BTreeMap<String, String>,
    /// Já se viu que ela não troca a taxa de vídeo, embora diga que sim.
    #[serde(default)]
    pub taxa_fixa: bool,
    /// É a de demonstração, que o próprio app faz; veja `simulada.rs`.
    #[serde(default)]
    pub demonstracao: bool,
}

const SEM_NOME: &str = "Câmera";

fn porta_onvif() -> u16 {
    crate::achar::PORTA_ONVIF
}

fn porta_rtsp() -> u16 {
    554
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dados {
    /// Da primeira versão, que só guardava uma.
    #[serde(skip_serializing)]
    camera: Option<Camera>,
    /// O arquivo existe e não pôde ser lido: gravar por cima apagaria as câmeras.
    #[serde(skip)]
    ilegivel: bool,
    pub cameras: Vec<Camera>,
    /// A câmera escolhida.
    pub atual: usize,
    /// Todas lado a lado, em vez de só a escolhida.
    pub grade: bool,
    pub alta: bool,
    /// De 0 a 1.
    pub volume: f64,
    pub mudo: bool,
    /// Nada é a padrão do Windows.
    pub saida: Option<Saida>,
    /// De 0,1 a 1.
    pub velocidade: f64,
    pub preencher: bool,
    /// Só na tela: gravações e fotos ficam como a câmera enviou.
    pub realce: Realce,
    /// O painel de movimento e posições está aberto.
    pub painel: bool,
    /// Nada enquanto o usuário não mexer: vale *Vídeos\SharkNVR*.
    pub pasta: Option<PathBuf>,
    pub gravar_movimento: bool,
    /// Em GB, para os trechos com movimento.
    pub limite: u32,
    pub tema: Tema,
    pub cor: Cor,
    /// Procurar versão nova uma vez por dia e instalar com o app fechado.
    pub atualizar: bool,
}

impl Default for Dados {
    fn default() -> Self {
        Self {
            camera: None,
            ilegivel: false,
            cameras: Vec::new(),
            atual: 0,
            grade: true,
            alta: true,
            volume: 0.8,
            mudo: true,
            saida: None,
            velocidade: 0.5,
            preencher: false,
            realce: Realce::default(),
            painel: true,
            pasta: None,
            gravar_movimento: false,
            limite: 20,
            tema: Tema::Sistema,
            cor: Cor::Shark,
            atualizar: true,
        }
    }
}

/// `SHARKNVR_DADOS` separa os dados de um teste dos reais.
pub fn pasta() -> PathBuf {
    env::var_os("SHARKNVR_DADOS").map_or_else(
        || PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default()).join("SharkNVR"),
        PathBuf::from,
    )
}

impl Camera {
    pub fn nova(nome: String, a: &Acesso) -> io::Result<Self> {
        Ok(Self {
            nome,
            host: a.host.clone(),
            usuario: a.usuario.clone(),
            senha: BASE64_STANDARD.encode(cifrar(a.senha.as_bytes(), true)?),
            porta_onvif: a.porta_onvif,
            porta_rtsp: a.porta_rtsp,
            posicoes: BTreeMap::new(),
            taxa_fixa: false,
            demonstracao: false,
        })
    }

    /// Põe os nomes do usuário na lista que veio da câmera e esquece os das posições que não existem mais: o
    /// código pode voltar em outra. Diz se esqueceu algum.
    pub fn nomear(&mut self, v: &mut [Posicao]) -> bool {
        let antes = self.posicoes.len();
        self.posicoes.retain(|id, _| v.iter().any(|p| p.id == *id));
        for p in v {
            if let Some(n) = self.posicoes.get(&p.id) {
                p.nome.clone_from(n);
            }
        }
        self.posicoes.len() != antes
    }

    pub fn rotulo(&self) -> &str {
        if self.nome.is_empty() { SEM_NOME } else { &self.nome }
    }

    /// `None` se a senha foi cifrada por outra conta ou em outro computador.
    pub fn acesso(&self) -> Option<Acesso> {
        // A de demonstração muda de portas a cada abertura do app.
        if self.demonstracao {
            return crate::simulada::demonstracao().ok();
        }
        let senha = cifrar(&BASE64_STANDARD.decode(&self.senha).ok()?, false).ok()?;
        Some(Acesso {
            host: self.host.clone(),
            porta_onvif: self.porta_onvif,
            porta_rtsp: self.porta_rtsp,
            usuario: self.usuario.clone(),
            senha: String::from_utf8(senha).ok()?,
        })
    }
}

/// O que o usuário digitou como endereço: só o nome ou o IP, com as portas se não forem as de costume.
pub fn endereco(texto: &str) -> Option<(String, u16, u16)> {
    let t = texto.trim();
    let t = t.split_once("://").map_or(t, |x| x.1);
    let t = t.split('/').next()?;
    let mut partes = t.split(':');
    let host = partes.next()?.trim().to_string();
    let mut porta = |padrao: u16| partes.next().map_or(Some(padrao), |p| p.parse().ok());
    let (onvif, rtsp) = (porta(porta_onvif())?, porta(porta_rtsp())?);
    let certo = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    (certo && partes.next().is_none()).then_some((host, onvif, rtsp))
}

impl Dados {
    pub fn ler() -> Self {
        Self::ler_de(&pasta())
    }

    fn ler_de(pasta: &Path) -> Self {
        let arquivo = pasta.join("dados.json");
        let mut lido = fs::read(&arquivo);
        // Um antivírus ou uma cópia de segurança pode segurar o arquivo por um instante.
        for _ in 0..5 {
            match &lido {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    thread::sleep(Duration::from_millis(60));
                    lido = fs::read(&arquivo);
                }
                _ => break,
            }
        }
        match lido {
            Ok(b) => Self::de(&b).unwrap_or_else(|_| {
                // Estragado: guarda uma cópia, para nada se perder sem aviso.
                _ = fs::rename(&arquivo, pasta.join("dados-com-defeito.json"));
                Self::default()
            }),
            Err(e) => Self {
                ilegivel: e.kind() != io::ErrorKind::NotFound,
                ..Self::default()
            },
        }
    }

    fn de(b: &[u8]) -> serde_json::Result<Self> {
        let mut d: Self = serde_json::from_slice(b)?;
        if let Some(c) = d.camera.take()
            && d.cameras.is_empty()
        {
            d.cameras.push(c);
        }
        d.atual = d.atual.min(d.cameras.len().saturating_sub(1));
        Ok(d)
    }

    /// `nome`, com um número se outra câmera já o usa: ele também vai no nome dos arquivos. `menos` é a câmera
    /// que está recebendo o nome.
    pub fn nome_livre(&self, nome: &str, menos: Option<usize>) -> String {
        let nome = Some(nome.trim()).filter(|n| !n.is_empty()).unwrap_or(SEM_NOME);
        let igual = |a: &str, b: &str| em_arquivo(a).to_lowercase() == em_arquivo(b).to_lowercase();
        let livre = |n: &str| {
            let mut v = self.cameras.iter().enumerate();
            !v.any(|(i, c)| Some(i) != menos && igual(c.rotulo(), n))
        };
        if livre(nome) {
            return nome.into();
        }
        let mut v = (2..).map(|i| format!("{nome} {i}"));
        v.find(|n| livre(n)).unwrap_or_default()
    }

    pub fn guardar(&self) -> io::Result<()> {
        if self.ilegivel {
            return Err(io::Error::other(
                "o arquivo com as suas câmeras está em uso por outro programa. Feche e abra o SharkNVR",
            ));
        }
        gravar(&pasta().join("dados.json"), &serde_json::to_vec_pretty(self)?)
    }

    /// Para a câmera de número `i`.
    pub fn opcoes(&self, padrao: &Path, i: usize) -> Opcoes {
        Opcoes {
            nome: em_arquivo(self.cameras.get(i).map_or(SEM_NOME, Camera::rotulo)),
            pasta: self.pasta.clone().unwrap_or_else(|| padrao.to_path_buf()),
            movimento: self.gravar_movimento,
            limite: u64::from(self.limite.max(1)) << 30,
        }
    }
}

/// O nome da câmera sem o que o Windows não aceita em arquivos.
fn em_arquivo(nome: &str) -> String {
    let troca = |c: char| {
        if c.is_control() || "<>:\"/\\|?*".contains(c) {
            '-'
        } else {
            c
        }
    };
    let n: String = nome.chars().map(troca).take(60).collect();
    n.trim().trim_end_matches('.').to_string()
}

/// Nunca deixa o arquivo pela metade.
fn gravar(arquivo: &Path, b: &[u8]) -> io::Result<()> {
    if let Some(p) = arquivo.parent() {
        fs::create_dir_all(p)?;
    }
    let novo = arquivo.with_extension(format!("{}.novo", std::process::id()));
    let mut f = File::create(&novo)?;
    f.write_all(b)?;
    // Sem isto, uma queda de energia pode deixar o nome novo com o arquivo ainda vazio.
    f.sync_all()?;
    drop(f);
    fs::rename(&novo, arquivo)
}

fn cifrar(dados: &[u8], fechar: bool) -> io::Result<Vec<u8>> {
    let entrada = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(dados.len()).map_err(io::Error::other)?,
        pbData: dados.as_ptr().cast_mut(),
    };
    let mut saida = CRYPT_INTEGER_BLOB::default();
    // SAFETY: a entrada vive até o fim da chamada, que só a lê; a saída é alocada pelo
    // Windows e liberada aqui depois de copiada.
    unsafe {
        if fechar {
            CryptProtectData(
                &entrada,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut saida,
            )
        } else {
            CryptUnprotectData(&entrada, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida)
        }
        .map_err(io::Error::other)?;
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(saida.pbData.cast())));
        Ok(v)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_senha_nao_fica_legivel() {
        let a = Acesso {
            host: "192.168.0.9".into(),
            porta_onvif: 2020,
            porta_rtsp: 554,
            usuario: "casa".into(),
            senha: "S3nh@ção".into(),
        };
        let c = Camera::nova("Sala".into(), &a).unwrap();
        let t = serde_json::to_string(&c).unwrap();
        assert!(!t.contains("S3nh") && !format!("{a:?}").contains("S3nh"));
        let mut c: Camera = serde_json::from_str(&t).unwrap();
        assert_eq!(c.acesso(), Some(a));
        c.senha = "AAAA".into();
        assert_eq!(c.acesso(), None);
    }

    #[test]
    fn a_camera_da_primeira_versao_continua() {
        let velho = r#"{"camera": {"host": "192.168.0.9", "usuario": "casa", "senha": "AAAA"}, "alta": false}"#;
        let d = Dados::de(velho.as_bytes()).unwrap();
        assert_eq!((d.cameras.len(), d.alta), (1, false));
        assert_eq!(d.cameras[0].rotulo(), "Câmera");
        let d = Dados {
            saida: Some(Saida {
                id: "{0.0.0}.{a}".into(),
                nome: "Fone (USB)".into(),
            }),
            ..d
        };
        let novo = serde_json::to_vec(&d).unwrap();
        assert_eq!(Dados::de(&novo).unwrap(), d);
    }

    #[test]
    fn um_arquivo_preso_nao_e_apagado() {
        use std::os::windows::fs::OpenOptionsExt;
        let pasta = env::temp_dir().join(format!("sharknvr-dados-{}", std::process::id()));
        assert_eq!(Dados::ler_de(&pasta), Dados::default());
        let arquivo = pasta.join("dados.json");
        gravar(&arquivo, br#"{"volume": 0.25}"#).unwrap();
        let preso = File::options().read(true).share_mode(0).open(&arquivo).unwrap();
        let d = Dados::ler_de(&pasta);
        assert!(d.ilegivel && d.guardar().is_err());
        drop(preso);
        assert_eq!(Dados::ler_de(&pasta).volume, 0.25);
        fs::remove_dir_all(pasta).unwrap();
    }

    #[test]
    fn posicoes_renomeadas() {
        let p = |id: &str, nome: &str| Posicao {
            id: id.into(),
            nome: nome.into(),
        };
        let velho = r#"{"host": "a", "usuario": "b", "senha": "", "posicoes": {"1": "Rua", "7": "Sumiu"}}"#;
        let mut c: Camera = serde_json::from_str(velho).unwrap();
        let mut v = [p("1", "Portão"), p("2", "Quintal")];
        assert!(c.nomear(&mut v));
        assert_eq!(v, [p("1", "Rua"), p("2", "Quintal")]);
        assert_eq!(c.posicoes.len(), 1);
        assert!(!c.nomear(&mut v));
    }

    #[test]
    fn nomes_sem_repetir() {
        let c = |nome: &str| Camera {
            nome: nome.into(),
            host: String::new(),
            usuario: String::new(),
            senha: String::new(),
            porta_onvif: 1,
            porta_rtsp: 1,
            posicoes: BTreeMap::new(),
            taxa_fixa: false,
            demonstracao: false,
        };
        let d = Dados {
            cameras: vec![c("Sala"), c("sala 2"), c("Rua: portão.")],
            ..Dados::default()
        };
        assert_eq!(d.nome_livre(" Sala ", None), "Sala 3");
        assert_eq!(d.nome_livre("Sala", Some(0)), "Sala");
        assert_eq!(d.nome_livre("", None), "Câmera");
        assert_eq!(d.opcoes(Path::new("x"), 2).nome, "Rua- portão");
    }

    #[test]
    fn enderecos_digitados() {
        let certo = |t, h: &str, o, r| assert_eq!(endereco(t), Some((h.into(), o, r)), "{t}");
        certo(" 192.168.0.9 ", "192.168.0.9", 2020, 554);
        certo("rtsp://192.168.0.9/stream1", "192.168.0.9", 2020, 554);
        certo("camera.local:8000:8554", "camera.local", 8000, 8554);
        for ruim in ["", "a b", "x:y", "a@b", "1.1.1.1:1:2:3", "casa:99999"] {
            assert_eq!(endereco(ruim), None, "{ruim}");
        }
    }
}
