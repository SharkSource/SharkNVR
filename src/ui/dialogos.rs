//! As caixas de diálogo.

use super::tema::*;
use super::{Campo, Enviar, Janela, Message, Pergunta};
use nucleo::dados::Camera;
use std::rc::Rc;
use windows_reactor::*;

/// Do texto e do campo, para começarem na mesma linha.
const LARGURA: f64 = 360.0;

impl Janela {
    pub(super) fn dialogo(&self, e: &Enviar) -> ContentDialog {
        let base = ContentDialog::new()
            .close_button_text("Cancelar")
            .default_button(ContentDialogButton::Primary)
            .is_open(self.pergunta.is_some())
            .on_closed(e.callback(Message::Dialogo));
        // O que não tem volta não fica a um Enter de distância.
        let sem_volta = || base.clone().default_button(ContentDialogButton::Close);
        let recado = |t: &str| texto(t, CORPO).text_wrapping(TextWrapping::Wrap).width(LARGURA);
        let nome = |i: usize| self.dados.cameras.get(i).map_or("", Camera::rotulo);
        let campo = |n: &str| {
            TextBox::new()
                .width(LARGURA)
                .automation_name("Nome da posição")
                .placeholder_text("Nome da posição")
                .text(n)
                .on_text_changed(e.callback(|t: Rc<str>| Message::Campo(Campo::Nome, t.to_string())))
        };
        match &self.pergunta {
            None => base,
            Some(Pergunta::Nome(n)) => base
                .title("Salvar a posição atual")
                .primary_button_text("Salvar")
                .content(campo(n)),
            Some(Pergunta::Renomear(p)) => base
                .title("Renomear a posição")
                .primary_button_text("Renomear")
                .content(StackPanel::new().spacing(8.0).children((
                    campo(&p.nome),
                    explicacao("O nome muda só no SharkNVR. No app do fabricante, continua o de antes.").width(LARGURA),
                ))),
            Some(Pergunta::ApagarPosicao(p)) => sem_volta()
                .title(format!("Apagar a posição “{}”?", p.nome))
                .primary_button_text("Apagar")
                .content(recado("Ela some também do app do fabricante.")),
            Some(Pergunta::ApagarArquivo(p)) => sem_volta()
                .title("Mandar para a lixeira?")
                .primary_button_text("Apagar")
                .content(recado(&p.file_name().unwrap_or_default().to_string_lossy())),
            Some(Pergunta::Remover(i)) => sem_volta()
                .title(format!("Remover “{}” do SharkNVR?", nome(*i)))
                .primary_button_text("Remover")
                .content(recado(
                    "As gravações ficam. Para voltar a ver a câmera, será preciso digitar a senha.",
                )),
            Some(Pergunta::Reiniciar(i)) => sem_volta()
                .title(format!("Reiniciar “{}”?", nome(*i)))
                .primary_button_text("Reiniciar")
                .content(recado(
                    "A imagem e as gravações param por cerca de um minuto, inclusive no cartão de memória.",
                )),
        }
    }
}
