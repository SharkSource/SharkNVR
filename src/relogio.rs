//! Datas sem depender de outra biblioteca: a hora local do Windows e a UTC do ONVIF.

use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub ano: i64,
    pub mes: u32,
    pub dia: u32,
    pub hora: u32,
    pub minuto: u32,
    pub segundo: u32,
}

/// Segundos desde 1970, em UTC.
pub fn agora() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Data {
    pub fn local() -> Self {
        // SAFETY: só preenche e devolve uma estrutura.
        let t = unsafe { GetLocalTime() };
        Self {
            ano: t.wYear.into(),
            mes: t.wMonth.into(),
            dia: t.wDay.into(),
            hora: t.wHour.into(),
            minuto: t.wMinute.into(),
            segundo: t.wSecond.into(),
        }
    }

    pub fn de_segundos(s: i64) -> Self {
        // Algoritmo de Howard Hinnant, com o ano começando em março.
        let (dias, resto) = (s.div_euclid(86_400), s.rem_euclid(86_400) as u32);
        let z = dias + 719_468;
        let era = z.div_euclid(146_097);
        let d = z.rem_euclid(146_097);
        let a = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
        let no_ano = d - (365 * a + a / 4 - a / 100);
        let m = (5 * no_ano + 2) / 153;
        let mes = if m < 10 { m + 3 } else { m - 9 };
        Self {
            ano: a + era * 400 + i64::from(mes <= 2),
            mes: mes as u32,
            dia: (no_ano - (153 * m + 2) / 5 + 1) as u32,
            hora: resto / 3600,
            minuto: resto / 60 % 60,
            segundo: resto % 60,
        }
    }

    pub fn em_segundos(self) -> i64 {
        let (mes, dia) = (i64::from(self.mes), i64::from(self.dia));
        let a = self.ano - i64::from(mes <= 2);
        let era = a.div_euclid(400);
        let no_era = a.rem_euclid(400);
        let no_ano = (153 * (if mes > 2 { mes - 3 } else { mes + 9 }) + 2) / 5 + dia - 1;
        let dias = era * 146_097 + no_era * 365 + no_era / 4 - no_era / 100 + no_ano - 719_468;
        dias * 86_400 + i64::from(self.hora * 3600 + self.minuto * 60 + self.segundo)
    }

    /// Como o ONVIF pede.
    pub fn iso(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            self.ano, self.mes, self.dia, self.hora, self.minuto, self.segundo
        )
    }

    /// Nome de arquivo que fica em ordem quando ordenado como texto.
    pub fn arquivo(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}.{:02}.{:02}",
            self.ano, self.mes, self.dia, self.hora, self.minuto, self.segundo
        )
    }

    /// O contrário de `arquivo`; o que vier depois, como « (parte 2)», é ignorado.
    pub fn do_arquivo(nome: &str) -> Option<Self> {
        let b = nome.as_bytes().get(..19)?;
        let certo = b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b'.',
            _ => c.is_ascii_digit(),
        });
        let n = |de: usize, ate: usize| b[de..ate].iter().fold(0u32, |a, c| a * 10 + u32::from(c - b'0'));
        certo.then(|| Self {
            ano: n(0, 4).into(),
            mes: n(5, 7),
            dia: n(8, 10),
            hora: n(11, 13),
            minuto: n(14, 16),
            segundo: n(17, 19),
        })
    }

    /// Só o dia, para comparar.
    pub fn dia(self) -> (i64, u32, u32) {
        (self.ano, self.mes, self.dia)
    }

    /// Quantos segundos do dia já passaram.
    pub fn no_dia(self) -> u32 {
        self.hora * 3600 + self.minuto * 60 + self.segundo
    }

    /// O dia como se fala: hoje, ontem, e o ano só quando é outro.
    pub fn dia_falado(self, hoje: Self) -> String {
        let t = self.dia_por_extenso();
        let t = match t.rsplit_once(" de ") {
            Some((sem_ano, _)) if self.ano == hoje.ano => sem_ano.to_string(),
            _ => t,
        };
        let ontem = Self::de_segundos(hoje.em_segundos() - 86_400);
        match self.dia() {
            d if d == hoje.dia() => format!("Hoje, {t}"),
            d if d == ontem.dia() => format!("Ontem, {t}"),
            _ => t,
        }
    }

    pub fn dia_por_extenso(self) -> String {
        const MESES: [&str; 12] = [
            "janeiro",
            "fevereiro",
            "março",
            "abril",
            "maio",
            "junho",
            "julho",
            "agosto",
            "setembro",
            "outubro",
            "novembro",
            "dezembro",
        ];
        let mes = MESES.get(self.mes.wrapping_sub(1) as usize).unwrap_or(&"?");
        format!("{} de {mes} de {}", self.dia, self.ano)
    }

    pub fn horario(self) -> String {
        format!("{:02}:{:02}:{:02}", self.hora, self.minuto, self.segundo)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn vai_e_volta() {
        assert_eq!(Data::de_segundos(0).iso(), "1970-01-01T00:00:00Z");
        assert_eq!(Data::de_segundos(1_709_210_096).iso(), "2024-02-29T12:34:56Z");
        for s in [0, 951_782_400, 1_709_210_096, 1_798_761_599, 4_102_444_800] {
            assert_eq!(Data::de_segundos(s).em_segundos(), s);
        }
    }

    #[test]
    fn dias() {
        let d = |t: &str| Data::do_arquivo(&format!("{t} 10.00.00")).unwrap();
        let hoje = d("2027-01-01");
        assert_eq!(hoje.dia_falado(hoje), "Hoje, 1 de janeiro");
        assert_eq!(d("2026-12-31").dia_falado(hoje), "Ontem, 31 de dezembro de 2026");
        assert_eq!(d("2027-03-05").dia_falado(hoje), "5 de março");
        assert_eq!(hoje.no_dia(), 36_000);
    }

    #[test]
    fn nome_de_arquivo() {
        let d = Data::de_segundos(1_709_210_096);
        assert_eq!(d.arquivo(), "2024-02-29 12.34.56");
        assert_eq!(Data::do_arquivo("2024-02-29 12.34.56 (parte 2)"), Some(d));
        for ruim in [
            "",
            "2024-02-29",
            "ferias na praia 2024",
            "2024-02-29 12:34:56",
            "çççççççççççç",
        ] {
            assert_eq!(Data::do_arquivo(ruim), None);
        }
    }
}
