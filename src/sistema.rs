//! Pedidos diretos ao Windows: janela, tela cheia, diálogos, lixeira e pastas conhecidas.
//!
//! Nos blocos `unsafe`, os textos e as estruturas vivem durante as chamadas e a janela é a do próprio app. O
//! que foge disto está explicado no lugar.

use std::cell::Cell;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// O mesmo número usado no `build.rs`.
const ICONE: usize = 1;

thread_local! {
    static ANTES: Cell<Option<(isize, WINDOWPLACEMENT)>> = const { Cell::new(None) };
}

fn da(janela: isize) -> HWND {
    HWND(janela as *mut c_void)
}

pub fn por_icone(janela: isize) {
    // SAFETY: o número no lugar do nome é previsto por LoadImageW.
    unsafe {
        let modulo = GetModuleHandleW(None).unwrap_or_default();
        for (tipo, l, a) in [(ICON_SMALL, SM_CXSMICON, SM_CYSMICON), (ICON_BIG, SM_CXICON, SM_CYICON)] {
            if let Ok(i) = LoadImageW(
                Some(modulo.into()),
                PCWSTR(ICONE as *const u16),
                IMAGE_ICON,
                GetSystemMetrics(l),
                GetSystemMetrics(a),
                LR_DEFAULTCOLOR,
            ) {
                SendMessageW(
                    da(janela),
                    WM_SETICON,
                    Some(WPARAM(tipo as usize)),
                    Some(LPARAM(i.0 as isize)),
                );
            }
        }
    }
}

/// O WinUI marca as janelas dele para a barra de tarefas nunca ficar atrás, nem em tela cheia: sem a marca, ela
/// sai da frente. Tira também a linha que o Windows desenha em volta da janela.
fn cobrir_tudo(h: HWND, sim: bool) {
    const MARCA: PCWSTR = w!("NonRudeHWND");
    let borda = if sim { DWMWA_COLOR_NONE } else { DWMWA_COLOR_DEFAULT };
    // SAFETY: a marca é só um número, sem nada a liberar; `borda` vive durante a chamada.
    unsafe {
        if sim {
            _ = RemovePropW(h, MARCA);
        } else {
            _ = SetPropW(h, MARCA, Some(HANDLE(1 as _)));
        }
        _ = DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR,
            (&raw const borda).cast(),
            size_of_val(&borda) as u32,
        );
    }
}

/// Só na thread da janela. Guarda a posição para voltar igual.
pub fn tela_cheia(janela: isize, sim: bool) {
    let h = da(janela);
    cobrir_tudo(h, sim);
    unsafe {
        match (sim, ANTES.take()) {
            (true, None) => {
                let estilo = GetWindowLongPtrW(h, GWL_STYLE);
                let mut p = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let mut m = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                _ = GetWindowPlacement(h, &mut p);
                if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
                    return;
                }
                ANTES.set(Some((estilo, p)));
                SetWindowLongPtrW(h, GWL_STYLE, estilo & !((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE).0 as isize));
                let RECT {
                    left,
                    top,
                    right,
                    bottom,
                } = m.rcMonitor;
                _ = SetWindowPos(
                    h,
                    Some(HWND_TOP),
                    left,
                    top,
                    right - left,
                    bottom - top,
                    SWP_FRAMECHANGED,
                );
            }
            (false, Some((estilo, p))) => {
                SetWindowLongPtrW(h, GWL_STYLE, estilo);
                _ = SetWindowPlacement(h, &p);
                _ = SetWindowPos(
                    h,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            }
            (_, antes) => ANTES.set(antes),
        }
    }
}

/// Com a imagem ao vivo na frente, a tela não apaga. Gravando, ela pode apagar, mas o computador não suspende.
pub fn manter_acesa(tela: bool, computador: bool) {
    let mut como = ES_CONTINUOUS;
    if tela {
        como |= ES_DISPLAY_REQUIRED;
    }
    if computador {
        como |= ES_SYSTEM_REQUIRED;
    }
    unsafe { _ = SetThreadExecutionState(como) };
}

/// Bloqueia até o usuário escolher; chame fora da thread da janela.
pub fn escolher_pasta(janela: isize) -> Option<PathBuf> {
    // SAFETY: a thread é própria desta escolha e inicia o COM antes de usá-lo.
    unsafe {
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        d.Show(Some(da(janela))).ok()?;
        let t = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let p = t.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(t.0 as _));
        p
    }
}

/// Abre no programa que o usuário escolheu para o tipo de arquivo.
pub fn abrir(janela: isize, p: &Path) -> bool {
    let p = HSTRING::from(p);
    let r = unsafe { ShellExecuteW(Some(da(janela)), w!("open"), &p, None, None, SW_SHOWNORMAL) };
    // O Windows devolve um número maior que 32 quando dá certo.
    r.0 as isize > 32
}

/// Manda para a lixeira. Chame fora da thread da janela.
pub fn apagar(p: &Path) -> bool {
    // SAFETY: a thread inicia o COM antes de usá-lo.
    unsafe {
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let tentar = || -> windows::core::Result<bool> {
            let o: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            o.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_NO_UI)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p), None)?;
            o.DeleteItem(&item, None)?;
            o.PerformOperations()?;
            Ok(!o.GetAnyOperationsAborted()?.as_bool())
        };
        tentar().unwrap_or(false)
    }
}

/// *Vídeos\\SharkNVR*, onde o usuário procuraria.
pub fn pasta_das_gravacoes() -> PathBuf {
    // SAFETY: o Windows aloca o texto, copiado antes de ser liberado.
    let videos = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None)
            .ok()
            .and_then(|t| {
                let c = t.to_string().ok().map(PathBuf::from);
                CoTaskMemFree(Some(t.0 as _));
                c
            })
    };
    videos.unwrap_or_else(nucleo::dados::pasta).join("SharkNVR")
}

/// Abre o Explorador com o arquivo selecionado.
pub fn mostrar_na_pasta(p: &Path) {
    // As aspas vão no meio do argumento, o que o Rust não faria sozinho. Nomes de arquivo não têm aspas.
    _ = Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", p.display()))
        .spawn();
}
