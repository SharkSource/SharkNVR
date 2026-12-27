//! A roda do mouse. O windows-reactor não a oferece, e no WinUI 3 ela não passa pela fila de mensagens nem pelas
//! janelas: só chega pelo evento nativo `PointerWheelChanged`. Igual à do SharkFotos.
//!
//! O caminho até um objeto nativo é o foco. O primeiro elemento que o recebe leva à raiz da janela, e o evento é
//! seguido nela, onde chega tudo o que nenhuma área com rolagem usou.
//!
//! As posições dos métodos e os números das interfaces são os dos metadados do Windows App SDK
//! (`Microsoft.UI.Xaml.winmd` e `Microsoft.UI.winmd`), que não mudam depois de publicados.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, S_OK};
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::core::{GUID, HRESULT, IUnknown, Interface, Result, h};

type Objeto = *mut c_void;

const QUALQUER: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const AGIL: GUID = GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);
const FOCO: GUID = GUID::from_u128(0xe73dce04_e23a_5fb3_96ab_7df04c51dff2);
const AVISO: GUID = GUID::from_u128(0x0908c407_1c7d_5de3_9c50_d971c62ec8ec);
const ELEMENTO: GUID = GUID::from_u128(0xc3c01020_320c_5cf6_9d24_d396bbfa4d8b);
/// `EventHandler<GettingFocusEventArgs>`, calculado pela regra do WinRT.
const AO_FOCAR: GUID = GUID::from_u128(0x19b68d80_e219_5e3f_ac5b_6766fe4188ca);
const AO_RODAR: GUID = GUID::from_u128(0xa48a71e1_8bb4_5597_9e31_903a3f6a04fb);

const FOCO_SEGUIR: usize = 10;
const FOCO_NOVO: usize = 7;
const AVISO_ORIGEM: usize = 6;
const ELEMENTO_TAMANHO: usize = 108;
const ELEMENTO_JANELA: usize = 109;
const ELEMENTO_SEGUIR_RODA: usize = 166;
const JANELA_CONTEUDO: usize = 6;
const RODA_USADA: usize = 9;
const RODA_PONTO: usize = 11;
const PONTO_LUGAR: usize = 10;
const PONTO_DADOS: usize = 11;
const DADOS_DEITADA: usize = 10;
const DADOS_GIRO: usize = 19;

type Ler<T> = unsafe extern "system" fn(Objeto, *mut T) -> HRESULT;
type Seguir = unsafe extern "system" fn(Objeto, Objeto, *mut i64) -> HRESULT;
type LerPonto = unsafe extern "system" fn(Objeto, Objeto, *mut Objeto) -> HRESULT;
type Marcar = unsafe extern "system" fn(Objeto, u8) -> HRESULT;

/// Os dois em pontos lógicos, em relação ao elemento sob o mouse.
#[derive(Clone, Copy, Debug)]
pub struct Giro {
    /// Positivas para a frente.
    pub voltas: f64,
    pub ponto: (f64, f64),
    /// Do elemento sob o mouse.
    pub tamanho: (f64, f64),
}

/// Devolve se usou o giro.
type Rodou = Box<dyn Fn(Giro) -> bool>;

thread_local! {
    static RODOU: RefCell<Option<Rodou>> = const { RefCell::new(None) };
    /// A raiz que já é seguida, só para comparar.
    static RAIZ: Cell<Objeto> = const { Cell::new(null_mut()) };
}

/// `ao_rodar` toma o lugar do anterior. Precisa rodar na thread da janela, antes de ela ter foco.
pub fn seguir(ao_rodar: impl Fn(Giro) -> bool + 'static) {
    if RODOU.replace(Some(Box::new(ao_rodar))).is_some() {
        return;
    }
    // SAFETY: a interface pedida é a que tem o método, e quem recebe o aviso nunca some.
    _ = unsafe {
        RoGetActivationFactory::<IUnknown>(h!("Microsoft.UI.Xaml.Input.FocusManager"))
            .and_then(|f| como(&f, &FOCO))
            .and_then(|f| {
                let mut registro = 0;
                metodo::<Seguir>(&f, FOCO_SEGUIR)(f.as_raw(), FOCANDO.objeto(), &mut registro).ok()
            })
    };
}

/// # Safety
/// A posição precisa ser a de um método com a assinatura `T` na interface de `o`.
unsafe fn metodo<T>(o: &IUnknown, posicao: usize) -> T {
    // SAFETY: todo objeto COM começa com o endereço da tabela de métodos.
    unsafe { std::mem::transmute_copy(&*(*o.as_raw().cast::<*const Objeto>()).add(posicao)) }
}

/// Lê uma propriedade que é um objeto.
///
/// # Safety
/// O mesmo de `metodo`.
unsafe fn objeto(o: &IUnknown, posicao: usize) -> Result<IUnknown> {
    // SAFETY: a referência recebida passa a ser de quem chamou.
    unsafe {
        let mut p = null_mut();
        metodo::<Ler<Objeto>>(o, posicao)(o.as_raw(), &mut p).ok()?;
        dono(p)
    }
}

/// # Safety
/// `p` é nulo ou uma referência que ainda não tem dono.
unsafe fn dono(p: Objeto) -> Result<IUnknown> {
    if p.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: garantido por quem chama.
    Ok(unsafe { IUnknown::from_raw(p) })
}

fn como(o: &IUnknown, id: &GUID) -> Result<IUnknown> {
    let mut p = null_mut();
    // SAFETY: `query` só escreve em `p`, já com uma referência nossa.
    unsafe {
        o.query(id, &mut p).ok()?;
        dono(p)
    }
}

#[repr(C)]
struct Tabela {
    query: unsafe extern "system" fn(Objeto, *const GUID, *mut Objeto) -> HRESULT,
    mais: unsafe extern "system" fn(Objeto) -> u32,
    menos: unsafe extern "system" fn(Objeto) -> u32,
    chamar: unsafe extern "system" fn(Objeto, Objeto, Objeto) -> HRESULT,
}

/// Quem recebe um aviso do WinUI. São fixos, e por isso não contam referências.
#[repr(C)]
struct Ouvinte {
    tabela: &'static Tabela,
    id: GUID,
}

impl Ouvinte {
    fn objeto(&'static self) -> Objeto {
        std::ptr::from_ref(self).cast_mut().cast()
    }
}

static FOCANDO: Ouvinte = Ouvinte {
    tabela: &Tabela {
        query,
        mais: contar,
        menos: contar,
        chamar: focando,
    },
    id: AO_FOCAR,
};
static RODANDO: Ouvinte = Ouvinte {
    tabela: &Tabela {
        query,
        mais: contar,
        menos: contar,
        chamar: rodando,
    },
    id: AO_RODAR,
};

/// # Safety
/// Só para o WinUI, que entrega um `Ouvinte` e endereços válidos.
unsafe extern "system" fn query(este: Objeto, id: *const GUID, saida: *mut Objeto) -> HRESULT {
    // SAFETY: garantido por quem chama.
    unsafe {
        let conhece = [QUALQUER, AGIL, (*este.cast::<Ouvinte>()).id].contains(&*id);
        *saida = if conhece { este } else { null_mut() };
        if conhece { S_OK } else { E_NOINTERFACE }
    }
}

/// # Safety
/// Não usa o endereço.
unsafe extern "system" fn contar(_: Objeto) -> u32 {
    1
}

/// # Safety
/// Só para o WinUI, que entrega os argumentos de GettingFocus.
unsafe extern "system" fn focando(_: Objeto, _: Objeto, aviso: Objeto) -> HRESULT {
    // SAFETY: a referência continua de quem chamou, e cada posição é da interface que o método anterior devolve.
    _ = unsafe {
        let aviso = ManuallyDrop::new(IUnknown::from_raw(aviso));
        objeto(&aviso, FOCO_NOVO)
            .and_then(|e| como(&e, &ELEMENTO))
            .and_then(|e| objeto(&e, ELEMENTO_JANELA))
            .and_then(|j| objeto(&j, JANELA_CONTEUDO))
            .and_then(|raiz| {
                if RAIZ.replace(raiz.as_raw()) == raiz.as_raw() {
                    return Ok(());
                }
                let mut registro = 0;
                metodo::<Seguir>(&raiz, ELEMENTO_SEGUIR_RODA)(raiz.as_raw(), RODANDO.objeto(), &mut registro).ok()
            })
    };
    S_OK
}

/// # Safety
/// Só para o WinUI, que entrega os argumentos de PointerWheelChanged.
unsafe extern "system" fn rodando(_: Objeto, _: Objeto, aviso: Objeto) -> HRESULT {
    // SAFETY: como em `focando`.
    _ = unsafe {
        let aviso = ManuallyDrop::new(IUnknown::from_raw(aviso));
        girou(&aviso).and_then(|giro| match giro {
            Some(g) if RODOU.with_borrow(|f| f.as_ref().is_some_and(|f| f(g))) => {
                metodo::<Marcar>(&aviso, RODA_USADA)(aviso.as_raw(), 1).ok()
            }
            _ => Ok(()),
        })
    };
    S_OK
}

/// Nada se a roda é a horizontal.
///
/// # Safety
/// `aviso` precisa ser um IPointerRoutedEventArgs.
unsafe fn girou(aviso: &IUnknown) -> Result<Option<Giro>> {
    // SAFETY: como em `focando`. Um `bool` do WinRT ocupa um byte, e Point e Vector2 são dois `f32`.
    unsafe {
        let origem = como(&objeto(&como(aviso, &AVISO)?, AVISO_ORIGEM)?, &ELEMENTO)?;
        let mut p = null_mut();
        metodo::<LerPonto>(aviso, RODA_PONTO)(aviso.as_raw(), origem.as_raw(), &mut p).ok()?;
        let ponto = dono(p)?;
        let dados = objeto(&ponto, PONTO_DADOS)?;
        let (mut deitada, mut giro) = (0u8, 0i32);
        let (mut lugar, mut tamanho) = ([0f32; 2], [0f32; 2]);
        metodo::<Ler<u8>>(&dados, DADOS_DEITADA)(dados.as_raw(), &mut deitada).ok()?;
        metodo::<Ler<i32>>(&dados, DADOS_GIRO)(dados.as_raw(), &mut giro).ok()?;
        metodo::<Ler<[f32; 2]>>(&ponto, PONTO_LUGAR)(ponto.as_raw(), &mut lugar).ok()?;
        metodo::<Ler<[f32; 2]>>(&origem, ELEMENTO_TAMANHO)(origem.as_raw(), &mut tamanho).ok()?;
        let par = |v: [f32; 2]| (f64::from(v[0]), f64::from(v[1]));
        Ok((deitada == 0).then(|| Giro {
            voltas: f64::from(giro) / 120.0,
            ponto: par(lugar),
            tamanho: par(tamanho),
        }))
    }
}
