//! O app inteiro, menos a janela, contra a câmera simulada.

use nucleo::controle::{Controle, Ordem, Resposta};
use nucleo::gravacoes::{self, Tipo};
use nucleo::onvif::{Cliente, Falha};
use nucleo::player::{Aviso, Fase, Opcoes, Realce, Sessao, Tela};
use nucleo::simulada::{Modelo, Simulada};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

const PRAZO: Duration = Duration::from_secs(10);
/// Apresenta-se como a câmera em que o app foi testado.
const MODELO: Modelo = Modelo {
    marca: "tp-link",
    modelo: "Tapo MC510",
    alta: include_bytes!("simulada/alta.h264"),
    baixa: include_bytes!("simulada/baixa.h264"),
    movimento: None,
    som: true,
};

fn esperar<T: std::fmt::Debug>(r: &Receiver<T>, mut certo: impl FnMut(&T) -> bool) -> T {
    let ate = Instant::now() + PRAZO;
    let mut vistos = Vec::new();
    while let Ok(a) = r.recv_timeout(ate.saturating_duration_since(Instant::now())) {
        if certo(&a) {
            return a;
        }
        vistos.push(a);
    }
    panic!("não veio o esperado, só {vistos:?}");
}

fn pasta(nome: &str) -> PathBuf {
    std::env::temp_dir().join(format!("sharknvr-{nome}-{}", std::process::id()))
}

#[test]
fn comandos() {
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    let c = Cliente::conectar(&s.acesso()).unwrap();
    let f = c.ficha().unwrap();
    assert_eq!((f.marca.as_str(), f.modelo.as_str()), ("Mercusys", "MC510"));
    c.salvar("Rua <1> & 2").unwrap();
    let v = c.posicoes().unwrap();
    assert_eq!(v.len(), 3);
    c.ir(&v[1].id).unwrap();
    c.apagar(&v[0].id).unwrap();
    let mut i = c.imagem().unwrap();
    assert!(i[0].is_some() && i[1].is_none() && i[2].is_some());
    i[0].as_mut().unwrap().valor = 500.0;
    c.por_imagem(&i).unwrap();
    let t = c.taxa().unwrap().unwrap();
    assert_eq!((t.valor, t.minimo, t.maximo), (819.0, 256.0, 2048.0));
    c.por_taxa(2048).unwrap();
    assert_eq!(c.taxa().unwrap().unwrap().valor, 2048.0);
    let e = s.estado.lock().unwrap();
    assert_eq!(e.brilho, 100.0);
    assert_eq!(e.posicoes.len(), 2);
    assert!(e.pedidos.contains(&"GotoPreset 2".to_string()));
    assert_eq!(e.recusas, 0);
}

#[test]
fn taxa_que_a_camera_nao_troca() {
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    let (envia, recebe) = channel();
    let envia = Mutex::new(envia);
    let c = Controle::novo(s.acesso(), move |r| _ = envia.lock().unwrap().send(r));
    esperar(&recebe, |r| matches!(r, Resposta::Posicoes(_)));
    c.mandar(Ordem::Taxa(1536));
    esperar(&recebe, |r| matches!(r, Resposta::Taxa(Some(a)) if a.valor == 1536.0));
    s.estado.lock().unwrap().teimosa = true;
    c.mandar(Ordem::Taxa(2048));
    esperar(&recebe, |r| matches!(r, Resposta::TaxaFixa));
}

#[test]
fn senha_errada_nao_insiste() {
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    let mut a = s.acesso();
    a.senha = "outra".into();
    assert!(matches!(Cliente::conectar(&a), Err(Falha::Senha)));
    let (envia, recebe) = channel();
    let envia = Mutex::new(envia);
    let opcoes = Opcoes {
        nome: "Sala".into(),
        pasta: pasta("senha"),
        movimento: false,
        limite: 1,
    };
    let sessao = Sessao::nova(a.clone(), true, Arc::new(Tela::nova().unwrap()), opcoes, move |a| {
        _ = envia.lock().unwrap().send(a);
    })
    .unwrap();
    esperar(&recebe, |a| matches!(a, Aviso::Fase(Fase::Senha)));
    let (envia, respostas) = channel();
    let envia = Mutex::new(envia);
    let controle = Controle::novo(a, move |r| _ = envia.lock().unwrap().send(r));
    esperar(&respostas, |r| matches!(r, Resposta::Fora(Falha::Senha)));
    let antes = s.estado.lock().unwrap().recusas;
    sleep(Duration::from_secs(3));
    assert_eq!(s.estado.lock().unwrap().recusas, antes);
    drop((sessao, controle));
}

#[test]
fn a_camera_para_sozinha() {
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    let (envia, recebe) = channel();
    let envia = Mutex::new(envia);
    let c = Controle::novo(s.acesso(), move |r| _ = envia.lock().unwrap().send(r));
    esperar(&recebe, |r| matches!(r, Resposta::Posicoes(v) if v.len() == 2));
    let mandados = || -> Vec<String> {
        let e = s.estado.lock().unwrap();
        let v = e.pedidos.iter();
        v.filter(|p| p.starts_with("Cont") || *p == "Stop").cloned().collect()
    };
    let prazo = Duration::from_millis(300);
    for _ in 0..4 {
        c.mandar(Ordem::Mover(0.5, 0.0, prazo));
        sleep(Duration::from_millis(100));
    }
    // Repetir o mesmo lado não enche a câmera de pedidos.
    assert_eq!(mandados(), ["ContinuousMove 0.50 0.00"]);
    sleep(Duration::from_millis(600));
    assert_eq!(mandados().len(), 2);
    c.mandar(Ordem::Mover(0.0, -1.0, prazo));
    c.mandar(Ordem::Parar);
    c.mandar(Ordem::Parar);
    sleep(Duration::from_millis(500));
    let certo = ["ContinuousMove 0.50 0.00", "Stop", "ContinuousMove 0.00 -1.00", "Stop"];
    assert_eq!(mandados(), certo);

    s.estado.lock().unwrap().movimento = true;
    esperar(&recebe, |r| matches!(r, Resposta::Movimento(true, false)));
    s.estado.lock().unwrap().movimento = false;
    esperar(&recebe, |r| matches!(r, Resposta::Movimento(false, _)));
}

#[test]
fn ver_gravar_e_voltar() {
    ver_gravar(false);
}

/// O mesmo, em um PC sem placa de vídeo.
#[test]
fn ver_sem_placa_de_video() {
    ver_gravar(true);
}

fn ver_gravar(so_programa: bool) {
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    let pasta = pasta(if so_programa { "sem-placa" } else { "ver" });
    let (envia, recebe) = channel();
    let envia = Mutex::new(envia);
    let tela = Arc::new(Tela::com(so_programa).unwrap());
    tela.realcar(Realce::Leve);
    tela.redimensionar((640, 480), (1.0, 1.0));
    let opcoes = Opcoes {
        nome: "Sala".into(),
        pasta: pasta.clone(),
        movimento: true,
        limite: 1 << 30,
    };
    let sessao = Sessao::nova(s.acesso(), true, Arc::clone(&tela), opcoes.clone(), move |a| {
        _ = envia.lock().unwrap().send(a);
    })
    .unwrap();
    esperar(&recebe, |a| matches!(a, Aviso::Fase(Fase::AoVivo)));
    sleep(Duration::from_millis(2500));
    // Uma máquina ocupada demora a pegar o ritmo da câmera, de 15 quadros por segundo.
    let ate = Instant::now() + Duration::from_secs(15);
    while sessao.medidas().quadros < 12.0 && Instant::now() < ate {
        sleep(Duration::from_millis(250));
    }
    let m = sessao.medidas();
    assert_eq!((m.largura, m.altura), (2304, 1296));
    // As do GitHub não têm placa de vídeo e às vezes não chegam lá: nelas, basta a imagem andar.
    let minimo = if std::env::var_os("GITHUB_ACTIONS").is_some() {
        4.0
    } else {
        12.0
    };
    assert!((minimo..18.0).contains(&m.quadros), "{m:?}");

    // A imagem tem as cores certas e faixa preta em cima, porque a janela é mais alta que o vídeo.
    let (l, a, v) = tela.foto().unwrap();
    let ponto = |x: u32, y: u32| &v[((y * l + x) * 4) as usize..][..3];
    assert_eq!((l, a), (640, 480));
    assert_eq!(ponto(320, 10), [0, 0, 0]);
    // As seis faixas, perto da base, onde nada passa por cima: vermelha, verde, amarela, azul, rosa e ciano.
    let faixas = [0b100, 0b010, 0b110, 0b001, 0b101, 0b011];
    for (i, certa) in faixas.into_iter().enumerate() {
        let c = ponto((2 * i as u32 + 1) * l / 12, 408);
        for (canal, v) in c.iter().enumerate() {
            let aceso = certa >> canal & 1 == 1;
            assert!(if aceso { *v > 170 } else { *v < 70 }, "faixa {i}: {c:?}");
        }
    }

    sessao.foto(&opcoes);
    let Aviso::Foto(Ok(foto)) = esperar(&recebe, |a| matches!(a, Aviso::Foto(_))) else {
        panic!("sem foto");
    };
    let png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(foto).unwrap()));
    let i = png.read_info().unwrap();
    assert_eq!((i.info().width, i.info().height), (2304, 1296));

    sessao.gravar(true);
    sessao.movimento(true);
    esperar(&recebe, |a| {
        matches!(
            a,
            Aviso::Gravando {
                manual: true,
                movimento: true
            }
        )
    });
    // Outra qualidade no meio da gravação: o arquivo é fechado e outro começa.
    sleep(Duration::from_millis(1500));
    sessao.qualidade(false);
    // A imagem e o disco avisam de threads diferentes, em qualquer ordem: um só `esperar` para todos.
    let (mut salvou, mut vivo, mut gravando) = (false, false, false);
    esperar(&recebe, |a| {
        salvou |= matches!(a, Aviso::Salvou(_));
        vivo |= matches!(a, Aviso::Fase(Fase::AoVivo));
        gravando |= matches!(a, Aviso::Gravando { manual: true, .. });
        salvou && vivo && gravando
    });
    // A câmera caiu e voltou, com o arquivo novo já com algum vídeo.
    sleep(Duration::from_millis(800));
    s.estado.lock().unwrap().derrubar = true;
    esperar(&recebe, |a| matches!(a, Aviso::Fase(Fase::Caiu(_))));
    esperar(&recebe, |a| matches!(a, Aviso::Fase(Fase::AoVivo)));
    sleep(Duration::from_millis(1500));
    assert_eq!(sessao.medidas().largura, 640);
    assert_eq!(s.estado.lock().unwrap().conexoes, 1);
    drop(sessao);

    let v = gravacoes::listar(&pasta, &[]);
    let quantos = |t: Tipo| v.iter().filter(|a| a.tipo == t).count();
    assert_eq!([Tipo::Manual, Tipo::Movimento, Tipo::Foto].map(quantos), [3, 3, 1]);
    assert!(v.iter().all(|a| a.bytes > 10_000 && a.camera == "Sala"), "{v:?}");
    if std::env::var_os("SHARKNVR_GUARDAR").is_none() {
        std::fs::remove_dir_all(pasta).unwrap();
    } else {
        println!("{}", pasta.display());
    }
}

/// A de demonstração precisa funcionar em qualquer PC: é com ela que o app é conhecido e avaliado na loja.
#[test]
fn camera_de_demonstracao() {
    let a = nucleo::simulada::demonstracao().unwrap();
    assert!(nucleo::simulada::demonstracao().unwrap() == a);
    let c = Cliente::conectar(&a).unwrap();
    assert_eq!(c.ficha().unwrap().modelo, "Demonstração");
    assert_eq!(c.posicoes().unwrap().len(), 2);
}

/// Outro programa deste PC pode mandar qualquer coisa à porta dela, e o app não pode cair por isso.
#[test]
fn pedidos_estragados_nao_derrubam() {
    use std::io::{Read, Write};
    let s = Simulada::abrir(0, 0, MODELO).unwrap();
    for corpo in [
        "",
        "<a",
        "<a/>",
        "<Body/>",
        "<Body>x</Body>",
        "<Body><GetProfiles/></Body>",
    ] {
        let mut f = std::net::TcpStream::connect(("127.0.0.1", s.onvif)).unwrap();
        write!(f, "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n{corpo}", corpo.len()).unwrap();
        let mut r = String::new();
        f.read_to_string(&mut r).unwrap();
        assert!(r.starts_with("HTTP/1.1 400"), "{corpo}: {r}");
    }
    assert!(Cliente::conectar(&s.acesso()).is_ok());
}
