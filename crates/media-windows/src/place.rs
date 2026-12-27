//! Qual monitor a pessoa escolheu, e onde ele está.
//!
//! O seletor do Windows devolve um nome e um tamanho, e não diz de quem são. O lugar só vale quando eles são de
//! um único monitor e de nenhuma janela. Na dúvida não há lugar, e o ponteiro de quem controla anda por
//! deslocamentos em vez de clicar onde não devia.

use kkvm_media::Area;

/// Um monitor ligado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// Número que o sistema dá a ele enquanto está ligado.
    pub handle: isize,
    /// Nome interno, como `\\.\DISPLAY1`. Outro monitor pode ficar com ele depois.
    pub device: [u16; 32],
    /// Lugar em pixels de verdade, os mesmos do adaptador de entrada.
    pub area: Area,
}

/// Algo que o seletor podia oferecer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Um monitor, com o nome e o tamanho que o seletor lhe daria.
    Monitor {
        name: String,
        size: (u32, u32),
        monitor: Monitor,
    },
    /// Uma janela, pelo título.
    Window(String),
}

/// O monitor que foi escolhido, se só um pode ser ele.
pub fn find(name: &str, size: (u32, u32), offers: &[Offer]) -> Option<Monitor> {
    let mut found = offers.iter().filter_map(|offer| match offer {
        Offer::Monitor {
            name: theirs,
            size: large,
            monitor,
        } => (theirs == name && *large == size).then_some(Some(*monitor)),
        // O tamanho de uma janela muda a toda hora, então basta o título.
        Offer::Window(title) => (title == name).then_some(None),
    });
    let first = found.next()?;
    first.filter(|monitor| found.next().is_none() && fills(monitor.area, size))
}

/// Onde está agora o monitor que foi escolhido, se a imagem dele tem o tamanho `size`. `None` se ele foi
/// desligado.
///
/// O nome que o seletor mostra não serve para isto: quando um monitor sai, os outros podem ser renumerados.
pub fn follow(chosen: &Monitor, size: (u32, u32), now: &[Monitor]) -> Option<Option<Area>> {
    let same = now.iter().find(|m| m.device == chosen.device)?;
    // Com outro número pode ser outro monitor, ligado no lugar dele.
    let is_sure = same.handle == chosen.handle && fills(same.area, size);
    Some(is_sure.then_some(same.area))
}

fn fills(area: Area, size: (u32, u32)) -> bool {
    (area.width, area.height) == size
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: (u32, u32) = (1920, 1080);
    const LEFT: Monitor = monitor(3, area(-1920, 0, 1920, 1080));
    const MAIN: Monitor = monitor(1, area(0, 0, 1920, 1080));
    const LARGE: Monitor = monitor(2, area(1920, -300, 3840, 2160));

    const fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    const fn monitor(number: u16, area: Area) -> Monitor {
        Monitor {
            handle: number as isize * 100,
            device: [number; 32],
            area,
        }
    }

    fn offer(name: &str, monitor: Monitor) -> Offer {
        Offer::Monitor {
            name: name.into(),
            size: (monitor.area.width, monitor.area.height),
            monitor,
        }
    }

    #[test]
    fn um_monitor_que_so_pode_ser_ele_tem_lugar() {
        let offers = [offer("A", MAIN), offer("B", LARGE), offer("C", LEFT)];
        assert_eq!(find("A", FULL_HD, &offers), Some(MAIN));
        assert_eq!(find("B", (3840, 2160), &offers), Some(LARGE));
        assert_eq!(find("C", FULL_HD, &offers), Some(LEFT));
    }

    #[test]
    fn dois_monitores_iguais_nao_se_distinguem() {
        let offers = [offer("A", MAIN), offer("A", LEFT)];
        assert_eq!(find("A", FULL_HD, &offers), None);
        // Só o tamanho já os separa.
        let offers = [offer("A", MAIN), offer("A", LARGE)];
        assert_eq!(find("A", (3840, 2160), &offers), Some(LARGE));
    }

    #[test]
    fn uma_janela_nunca_passa_por_monitor() {
        let offers = [offer("A", MAIN), Offer::Window("Documento".into())];
        assert_eq!(find("Documento", FULL_HD, &offers), None);
        // Uma janela com o nome de um monitor deixa os dois sem lugar.
        let offers = [offer("A", MAIN), Offer::Window("A".into())];
        assert_eq!(find("A", FULL_HD, &offers), None);
        let offers = [Offer::Window("A".into()), offer("A", MAIN)];
        assert_eq!(find("A", FULL_HD, &offers), None);
    }

    #[test]
    fn sem_nome_ou_tamanho_iguais_nao_ha_lugar() {
        let offers = [offer("A", MAIN)];
        assert_eq!(find("B", FULL_HD, &offers), None);
        assert_eq!(find("A", (1920, 1200), &offers), None);
        assert_eq!(find("A", FULL_HD, &[]), None);
        // O monitor mudou de tamanho e o seletor ainda não sabe, ou o contrário.
        let stale = Offer::Monitor {
            name: "A".into(),
            size: FULL_HD,
            monitor: LARGE,
        };
        assert_eq!(find("A", FULL_HD, &[stale]), None);
    }

    #[test]
    fn o_escolhido_e_seguido_quando_muda_de_lugar_ou_de_tamanho() {
        let at = |monitor: Monitor, x, y, width, height| Monitor {
            area: area(x, y, width, height),
            ..monitor
        };
        let all = [MAIN, LEFT, LARGE];
        assert_eq!(follow(&LEFT, FULL_HD, &all), Some(Some(LEFT.area)));
        let moved = at(LEFT, 0, -1080, 1920, 1080);
        assert_eq!(
            follow(&LEFT, FULL_HD, &[MAIN, moved]),
            Some(Some(moved.area))
        );
        let turned = at(LEFT, -1080, 0, 1080, 1920);
        let now = [MAIN, turned];
        assert_eq!(follow(&LEFT, (1080, 1920), &now), Some(Some(turned.area)));
        // Enquanto a imagem ainda é a de antes, não há lugar.
        assert_eq!(follow(&LEFT, FULL_HD, &now), Some(None));
    }

    /// O perigo é clicar em um monitor vendo outro.
    #[test]
    fn outro_monitor_nunca_fica_no_lugar_do_escolhido() {
        assert_eq!(follow(&LEFT, FULL_HD, &[MAIN, LARGE]), None, "desligado");
        assert_eq!(follow(&LEFT, FULL_HD, &[]), None);
        // Outro igual, ligado na mesma saída.
        let other = Monitor {
            handle: 999,
            ..LEFT
        };
        assert_eq!(follow(&LEFT, FULL_HD, &[MAIN, other]), Some(None));
    }
}
