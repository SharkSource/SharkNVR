//! A cor de destaque dentro do WinUI. Os controles a buscam nos recursos do aplicativo, que a biblioteca de
//! interface não alcança: por isso estas duas interfaces, com os números que o Windows App SDK publica.

use std::ffi::c_void;
use windows::UI::Color;
use windows_collections::IMap;
use windows_core::{HRESULT, IInspectable, IUnknown, Interface, Result, RuntimeName, interface};
use windows_reference::IReference;

#[interface("4e0d09f5-4358-512c-a987-503b52848e95")]
unsafe trait IApplicationStatics: IUnknown {
    // As três de `IInspectable`, que não são usadas.
    fn GetIids(&self) -> HRESULT;
    fn GetRuntimeClassName(&self) -> HRESULT;
    fn GetTrustLevel(&self) -> HRESULT;
    fn Current(&self, app: *mut *mut c_void) -> HRESULT;
}

#[interface("06a8f4e7-1146-55af-820d-ebd55643b021")]
unsafe trait IApplication: IUnknown {
    // As três de `IInspectable`, que não são usadas.
    fn GetIids(&self) -> HRESULT;
    fn GetRuntimeClassName(&self) -> HRESULT;
    fn GetTrustLevel(&self) -> HRESULT;
    fn Resources(&self, recursos: *mut *mut c_void) -> HRESULT;
}

struct Application;

impl RuntimeName for Application {
    const NAME: &'static str = "Microsoft.UI.Xaml.Application";
}

/// O azul do mar, do mais claro ao mais escuro. No tema escuro o WinUI usa os claros, e vice-versa.
pub const AZUL: [(&str, [u8; 3]); 7] = [
    ("SystemAccentColorLight3", [0x8a, 0xdc, 0xec]),
    ("SystemAccentColorLight2", [0x4f, 0xc3, 0xdc]),
    ("SystemAccentColorLight1", [0x35, 0xad, 0xc8]),
    ("SystemAccentColor", [0x1a, 0x8c, 0xaa]),
    ("SystemAccentColorDark1", [0x0f, 0x6f, 0x8c]),
    ("SystemAccentColorDark2", [0x0b, 0x5a, 0x72]),
    ("SystemAccentColorDark3", [0x08, 0x45, 0x56]),
];

/// Põe o azul no lugar da cor do Windows, ou devolve a do Windows. Só na thread da janela.
pub fn pintar(azul: bool) -> Result<()> {
    let app: IApplicationStatics = windows_core::factory::<Application, _>()?;
    let (mut atual, mut recursos) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: cada chamada devolve uma referência nova, que passa a ser do `IUnknown` e é liberada com ele.
    let recursos = unsafe {
        app.Current(&mut atual).ok()?;
        let atual = IUnknown::from_raw(atual).cast::<IApplication>()?;
        atual.Resources(&mut recursos).ok()?;
        IUnknown::from_raw(recursos)
    };
    let recursos: IMap<IInspectable, IInspectable> = recursos.cast()?;
    for (nome, [r, g, b]) in AZUL {
        let nome: IInspectable = IReference::from(nome).cast()?;
        if azul {
            let cor = Color {
                A: 255,
                R: r,
                G: g,
                B: b,
            };
            recursos.Insert(&nome, &IReference::from(cor).cast::<IInspectable>()?)?;
        } else if recursos.HasKey(&nome)? {
            recursos.Remove(&nome)?;
        }
    }
    Ok(())
}
