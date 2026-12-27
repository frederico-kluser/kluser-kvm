//! O que instalar para a imagem funcionar, com os nomes que cada distribuição dá.

use crate::protocol::Piece;

/// Distribuições que usam os mesmos nomes de pacote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Debian,
    Fedora,
    Arch,
    Suse,
}

impl Family {
    /// Lê `/etc/os-release`: a própria distribuição, ou aquela de que ela diz derivar.
    fn parse(release: &str) -> Option<Self> {
        let field = |name: &str| {
            let mut lines = release.lines();
            let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
            value.unwrap_or_default().trim_matches(['"', '\''])
        };
        let names = field("ID").split(' ').chain(field("ID_LIKE").split(' '));
        names.into_iter().find_map(|name| match name {
            "debian" | "ubuntu" => Some(Self::Debian),
            "fedora" | "rhel" => Some(Self::Fedora),
            "arch" => Some(Self::Arch),
            "suse" | "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" => Some(Self::Suse),
            _ => None,
        })
    }

    const fn package(self, piece: Piece) -> Option<&'static str> {
        Some(match (piece, self) {
            (Piece::Helper, _) => return None,
            (Piece::Gstreamer, Self::Debian) => "gstreamer1.0-plugins-base",
            (Piece::Gstreamer, Self::Fedora) => "gstreamer1-plugins-base",
            (Piece::Gstreamer, Self::Arch) => "gst-plugins-base",
            (Piece::Gstreamer, Self::Suse) => "gstreamer-plugins-base",
            (Piece::Source, Self::Debian) => "gstreamer1.0-pipewire",
            (Piece::Source, Self::Fedora) => "pipewire-gstreamer",
            (Piece::Source, Self::Arch) => "gst-plugin-pipewire",
            (Piece::Source, Self::Suse) => "gstreamer-plugin-pipewire",
            (Piece::Encoder, Self::Debian) => "gstreamer1.0-plugins-ugly",
            // No Fedora, o x264 fica em um repositório à parte, e o OpenH264 vem no principal.
            (Piece::Encoder, Self::Fedora) => "gstreamer1-plugin-openh264",
            (Piece::Encoder, Self::Arch) => "gst-plugins-ugly",
            (Piece::Encoder, Self::Suse) => "gstreamer-plugins-ugly",
            (Piece::Decoder, Self::Debian) => "gstreamer1.0-libav",
            (Piece::Decoder, Self::Fedora) => "gstreamer1-plugin-openh264",
            (Piece::Decoder, Self::Arch) => "gst-libav",
            (Piece::Decoder, Self::Suse) => "gstreamer-plugins-libav",
        })
    }
}

/// O que falta, para a pessoa ler. `None` se nada falta.
pub(crate) fn describe(lacks: &[Piece], release: &str) -> Option<String> {
    if lacks.is_empty() {
        return None;
    }
    if lacks.contains(&Piece::Helper) {
        return Some(
            "Falta o programa kluser-kvm-imagem, que vem com o Kluser KVM. Instale-o de novo."
                .into(),
        );
    }
    let family = Family::parse(release);
    let packages = lacks.iter().map(|piece| family?.package(*piece));
    let Some(mut packages) = packages.collect::<Option<Vec<_>>>() else {
        return Some(
            "Para mostrar e ver telas, instale o GStreamer com os módulos do PipeWire, do x264 e do libav."
                .into(),
        );
    };
    packages.dedup();
    let all = match packages.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, others)) => format!("{} e {last}", others.join(", ")),
        None => return None,
    };
    Some(format!("Para mostrar e ver telas, instale {all}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU: &str = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"26.04\"\n";
    const MINT: &str = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
    const NOBARA: &str = "ID=nobara\nID_LIKE=\"rhel centos fedora\"\n";
    const TUMBLEWEED: &str = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n";
    const OTHER: &str = "PRETTY_NAME='Outra'\nID=outra\n";

    #[test]
    fn a_distribuicao_vem_do_sistema() {
        assert_eq!(Family::parse(UBUNTU), Some(Family::Debian));
        assert_eq!(Family::parse(MINT), Some(Family::Debian));
        assert_eq!(Family::parse(NOBARA), Some(Family::Fedora));
        assert_eq!(
            Family::parse("ID=cachyos\nID_LIKE=arch"),
            Some(Family::Arch)
        );
        assert_eq!(Family::parse(TUMBLEWEED), Some(Family::Suse));
        assert_eq!(Family::parse(OTHER), None);
        assert_eq!(Family::parse(""), None);
    }

    #[test]
    fn diz_o_que_instalar() {
        assert_eq!(describe(&[], UBUNTU), None);
        let one = describe(&[Piece::Source], UBUNTU).unwrap();
        assert_eq!(
            one,
            "Para mostrar e ver telas, instale gstreamer1.0-pipewire."
        );
        let all = [
            Piece::Gstreamer,
            Piece::Source,
            Piece::Encoder,
            Piece::Decoder,
        ];
        let arch = describe(&all, "ID=arch").unwrap();
        let expected =
            "instale gst-plugins-base, gst-plugin-pipewire, gst-plugins-ugly e gst-libav.";
        assert!(arch.ends_with(expected), "{arch}");
        // O mesmo pacote não aparece duas vezes.
        let fedora = describe(&all[2..], "ID=fedora").unwrap();
        assert!(
            fedora.ends_with("instale gstreamer1-plugin-openh264."),
            "{fedora}"
        );
        // Sem saber o nome do pacote, diz o que ele tem de trazer.
        let other = describe(&all, OTHER).unwrap();
        assert!(other.contains("PipeWire"), "{other}");
        // Sem o processo, nenhum pacote do sistema resolve.
        let helper = describe(&[Piece::Helper, Piece::Source], UBUNTU).unwrap();
        assert!(helper.contains("kluser-kvm-imagem"), "{helper}");
    }
}
