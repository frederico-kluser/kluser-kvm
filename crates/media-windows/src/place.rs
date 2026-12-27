//! Qual monitor a pessoa escolheu.
//!
//! O seletor do Windows devolve um nome e um tamanho, e não diz de quem são. O lugar só vale quando eles são de
//! um único monitor e de nenhuma janela. Na dúvida não há lugar, e o ponteiro de quem controla anda por
//! deslocamentos em vez de clicar onde não devia.

use kkvm_media::Area;

/// Algo que o seletor podia oferecer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Um monitor, com o nome e o tamanho que o seletor lhe daria.
    Monitor {
        name: String,
        size: (u32, u32),
        area: Area,
    },
    /// Uma janela, pelo título.
    Window(String),
}

/// O lugar do que foi escolhido, se só um monitor pode ser ele.
pub fn find(name: &str, size: (u32, u32), offers: &[Offer]) -> Option<Area> {
    let mut found = offers.iter().filter_map(|offer| match offer {
        Offer::Monitor {
            name: theirs,
            size: large,
            area,
        } => (theirs == name && *large == size).then_some(Some(*area)),
        // O tamanho de uma janela muda a toda hora, então basta o título.
        Offer::Window(title) => (title == name).then_some(None),
    });
    let first = found.next()?;
    first.filter(|area| found.next().is_none() && (area.width, area.height) == size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Area = area(-1920, 0, 1920, 1080);
    const MAIN: Area = area(0, 0, 1920, 1080);
    const LARGE: Area = area(1920, -300, 3840, 2160);

    const fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn monitor(name: &str, area: Area) -> Offer {
        Offer::Monitor {
            name: name.into(),
            size: (area.width, area.height),
            area,
        }
    }

    #[test]
    fn um_monitor_que_so_pode_ser_ele_tem_lugar() {
        let offers = [monitor("A", MAIN), monitor("B", LARGE), monitor("C", LEFT)];
        assert_eq!(find("A", (1920, 1080), &offers), Some(MAIN));
        assert_eq!(find("B", (3840, 2160), &offers), Some(LARGE));
        assert_eq!(find("C", (1920, 1080), &offers), Some(LEFT));
    }

    #[test]
    fn dois_monitores_iguais_nao_se_distinguem() {
        let offers = [monitor("A", MAIN), monitor("A", LEFT)];
        assert_eq!(find("A", (1920, 1080), &offers), None);
        // Só o tamanho já os separa.
        let offers = [monitor("A", MAIN), monitor("A", LARGE)];
        assert_eq!(find("A", (3840, 2160), &offers), Some(LARGE));
    }

    #[test]
    fn uma_janela_nunca_passa_por_monitor() {
        let offers = [monitor("A", MAIN), Offer::Window("Documento".into())];
        assert_eq!(find("Documento", (1920, 1080), &offers), None);
        // Uma janela com o nome de um monitor deixa os dois sem lugar.
        let offers = [monitor("A", MAIN), Offer::Window("A".into())];
        assert_eq!(find("A", (1920, 1080), &offers), None);
        let offers = [Offer::Window("A".into()), monitor("A", MAIN)];
        assert_eq!(find("A", (1920, 1080), &offers), None);
    }

    #[test]
    fn sem_nome_ou_tamanho_iguais_nao_ha_lugar() {
        let offers = [monitor("A", MAIN)];
        assert_eq!(find("B", (1920, 1080), &offers), None);
        assert_eq!(find("A", (1920, 1200), &offers), None);
        assert_eq!(find("A", (1920, 1080), &[]), None);
        // O monitor mudou de tamanho e o seletor ainda não sabe, ou o contrário.
        let stale = Offer::Monitor {
            name: "A".into(),
            size: (1920, 1080),
            area: LARGE,
        };
        assert_eq!(find("A", (1920, 1080), &[stale]), None);
    }
}
