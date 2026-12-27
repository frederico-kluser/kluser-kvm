use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use kkvm_transport::{Fence, Subnet};
use netdev::interface::ipv6_addr_flags::Ipv6AddrFlags;
use netdev::interface::types::InterfaceType;
use socket2::{Domain, Protocol, Socket, Type};

/// Espaço para uma rajada de imagem enquanto o programa está ocupado.
const RECEIVE_BUFFER: usize = 2 * 1024 * 1024;

/// Tipo de interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Cabo.
    Wired,
    /// Sem fio.
    WiFi,
    /// Ponte, VPN, máquina virtual ou outra que não é uma placa.
    Virtual,
    /// Este próprio computador, para ensaios.
    Loopback,
}

/// Uma interface em funcionamento, com ao menos um endereço que serve para uma sessão.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    /// Número no sistema.
    pub index: u32,
    /// Nome no sistema.
    pub name: String,
    /// Nome para mostrar.
    pub label: String,
    /// Tipo.
    pub kind: Kind,
    /// Endereços desta máquina e suas redes.
    pub subnets: Vec<Subnet>,
}

impl Interface {
    /// Interfaces utilizáveis. As placas vêm primeiro; VPN e máquinas virtuais, no fim.
    ///
    /// Havendo mais de uma placa, nenhuma é escolhida sozinha: a pessoa escolhe.
    pub fn list() -> Vec<Self> {
        find(|i| [v4(i), v6(i).map(|(net, _)| net).collect()].concat())
    }

    /// Placas para uma sessão pela internet. Não há VPN nem máquina virtual entre elas, e os endereços
    /// IPv6 temporários ficam no lugar dos permanentes, onde o sistema diz qual é qual.
    pub fn cards() -> Vec<Self> {
        let mut cards = find(|i| [v4(i), outward(&v6(i).collect::<Vec<_>>())].concat());
        cards.retain(|c| c.kind != Kind::Virtual);
        cards
    }

    /// Este próprio computador, para ensaios com as duas pontas na mesma máquina.
    pub fn loopback() -> Self {
        Self {
            index: 0,
            name: String::new(),
            label: "Este computador".into(),
            kind: Kind::Loopback,
            subnets: vec![Subnet {
                address: Ipv4Addr::LOCALHOST.into(),
                prefix: 8,
            }],
        }
    }

    /// Endereços permitidos em uma sessão por esta interface.
    pub fn fence(&self) -> Fence {
        match self.kind {
            Kind::Loopback => Fence::Loopback,
            _ => Fence::Lan(self.subnets.clone()),
        }
    }

    /// Endereço desta máquina na mesma rede de um par. `None` se o par não está ao alcance direto.
    pub fn towards(&self, peer: IpAddr) -> Option<IpAddr> {
        let peer = peer.to_canonical();
        self.subnets
            .iter()
            .find(|s| s.contains(peer))
            .map(|s| s.address)
    }

    /// Soquete UDP em uma porta livre.
    pub fn udp(&self, address: IpAddr) -> io::Result<std::net::UdpSocket> {
        bind_udp(self.near(address, Type::DGRAM, Protocol::UDP)?, address)
    }

    /// Soquete UDP que alcança a internet, mas só por esta interface.
    pub(crate) fn far_udp(&self, address: IpAddr) -> io::Result<std::net::UdpSocket> {
        bind_udp(self.socket(address, Type::DGRAM, Protocol::UDP)?, address)
    }

    /// Soquete TCP que alcança a internet, mas só por esta interface. Ainda não está conectado.
    pub(crate) fn far_tcp(&self, address: IpAddr) -> io::Result<std::net::TcpStream> {
        let socket = self.socket(address, Type::STREAM, Protocol::TCP)?;
        socket.bind(&SocketAddr::new(address, 0).into())?;
        Ok(socket.into())
    }

    /// Soquete TCP que espera conexões nesta interface.
    pub fn listen(&self, address: IpAddr, port: u16) -> io::Result<std::net::TcpListener> {
        let socket = self.near(address, Type::STREAM, Protocol::TCP)?;
        // No Windows, reutilizar o endereço permitiria a outro programa tomar a porta.
        #[cfg(windows)]
        socket.set_exclusive_address(true)?;
        #[cfg(not(windows))]
        socket.set_reuse_address(true)?;
        socket.bind(&SocketAddr::new(address, port).into())?;
        socket.listen(16)?;
        Ok(socket.into())
    }

    /// Soquete TCP ainda não conectado, para falar com um par desta rede.
    pub fn dial(&self, peer: IpAddr) -> io::Result<std::net::TcpStream> {
        let address = self.towards(peer).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NetworkUnreachable,
                "o endereço não está na rede escolhida",
            )
        })?;
        let socket = self.near(address, Type::STREAM, Protocol::TCP)?;
        socket.bind(&SocketAddr::new(address, 0).into())?;
        Ok(socket.into())
    }

    /// Soquete cujos pacotes nenhum roteador encaminha.
    fn near(&self, address: IpAddr, kind: Type, protocol: Protocol) -> io::Result<Socket> {
        let socket = self.socket(address, kind, protocol)?;
        if address.is_ipv4() {
            socket.set_ttl_v4(1)?;
        } else {
            socket.set_unicast_hops_v6(1)?;
        }
        Ok(socket)
    }

    fn socket(&self, address: IpAddr, kind: Type, protocol: Protocol) -> io::Result<Socket> {
        let domain = if address.is_ipv4() {
            Domain::IPV4
        } else {
            Domain::IPV6
        };
        let socket = Socket::new(domain, kind, Some(protocol))?;
        socket.set_nonblocking(true)?;
        if address.is_ipv6() {
            socket.set_only_v6(true)?;
        }
        self.pin(&socket, address)?;
        Ok(socket)
    }

    /// Impede que uma rota do sistema leve o tráfego por outra interface.
    ///
    /// O Windows já faz isso sozinho: um soquete ligado a um endereço só sai pela interface dele.
    #[cfg_attr(windows, expect(clippy::unnecessary_wraps))]
    fn pin(&self, socket: &Socket, address: IpAddr) -> io::Result<()> {
        if self.kind == Kind::Loopback {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let index = std::num::NonZeroU32::new(self.index);
            if address.is_ipv4() {
                socket.bind_device_by_index_v4(index)?;
            } else {
                socket.bind_device_by_index_v6(index)?;
            }
        }
        #[cfg(target_os = "linux")]
        socket.bind_device(Some(self.name.as_bytes()))?;
        let _ = (socket, address);
        Ok(())
    }
}

fn bind_udp(socket: Socket, address: IpAddr) -> io::Result<std::net::UdpSocket> {
    // Um limite menor do sistema não é erro.
    let _ = socket.set_recv_buffer_size(RECEIVE_BUFFER);
    let _ = socket.set_send_buffer_size(RECEIVE_BUFFER);
    socket.bind(&SocketAddr::new(address, 0).into())?;
    Ok(socket.into())
}

fn find(subnets: impl Fn(&netdev::Interface) -> Vec<Subnet>) -> Vec<Interface> {
    let mut found: Vec<_> = netdev::get_interfaces()
        .iter()
        .filter(|i| i.is_up() && i.is_running() && !i.is_loopback())
        .map(|i| Interface {
            index: i.index,
            name: i.name.clone(),
            label: i.friendly_name.clone().unwrap_or_else(|| i.name.clone()),
            kind: kind_of(i),
            subnets: subnets(i).into_iter().filter(is_usable).collect(),
        })
        .filter(|i| !i.subnets.is_empty())
        .collect();
    found.sort_by(|a, b| (a.kind, &a.label).cmp(&(b.kind, &b.label)));
    found
}

fn v4(interface: &netdev::Interface) -> Vec<Subnet> {
    let nets = interface.ipv4.iter();
    nets.map(|net| Subnet {
        address: net.addr().into(),
        prefix: net.prefix_len(),
    })
    .collect()
}

fn v6(interface: &netdev::Interface) -> impl Iterator<Item = (Subnet, Ipv6AddrFlags)> {
    interface.ipv6.iter().enumerate().map(|(n, net)| {
        let subnet = Subnet {
            address: net.addr().into(),
            prefix: net.prefix_len(),
        };
        let flags = interface.ipv6_addr_flags.get(n).copied();
        (subnet, flags.unwrap_or_default())
    })
}

/// Endereços IPv6 que este computador pode mostrar na internet.
///
/// Saem os que ainda não valem e os que estão deixando de valer. Onde o sistema criou endereços
/// temporários, ficam só eles: o permanente é sempre o mesmo, e identifica a máquina.
fn outward(addresses: &[(Subnet, Ipv6AddrFlags)]) -> Vec<Subnet> {
    // O Windows dá prefixo de 128 bits aos temporários. A rede de um endereço automático tem 64.
    let network = |s: &Subnet| match s.address {
        IpAddr::V6(ip) => ip.to_bits() >> 64,
        IpAddr::V4(_) => 0,
    };
    let valid = |f: &Ipv6AddrFlags| !(f.tentative || f.duplicated || f.deprecated);
    let valid: Vec<_> = addresses.iter().filter(|(_, f)| valid(f)).collect();
    let hides = |s: &Subnet| {
        let mut others = valid.iter();
        others.any(|(other, f)| f.temporary && network(other) == network(s))
    };
    valid
        .iter()
        .filter(|(subnet, flags)| flags.temporary || !hides(subnet))
        .map(|(subnet, _)| *subnet)
        .collect()
}

fn kind_of(interface: &netdev::Interface) -> Kind {
    if interface.is_tun() || !interface.is_physical() {
        return Kind::Virtual;
    }
    match interface.if_type {
        InterfaceType::Wireless80211 | InterfaceType::PeerToPeerWireless => Kind::WiFi,
        InterfaceType::Tunnel | InterfaceType::Bridge | InterfaceType::ProprietaryVirtual => {
            Kind::Virtual
        }
        _ => Kind::Wired,
    }
}

/// Endereços de enlace IPv6 ficam de fora: dependem do número da interface, que é diferente em cada
/// computador. Os IPv4 de autoconfiguração (169.254) também, porque a pilha de conexão os recusa.
fn is_usable(subnet: &Subnet) -> bool {
    match subnet.address {
        IpAddr::V4(ip) => !ip.is_link_local() && !ip.is_loopback() && !ip.is_unspecified(),
        IpAddr::V6(ip) => !ip.is_unicast_link_local() && !ip.is_loopback() && !ip.is_unspecified(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(address: &str, prefix: u8, flags: Ipv6AddrFlags) -> (Subnet, Ipv6AddrFlags) {
        let address = address.parse().expect("endereço");
        (Subnet { address, prefix }, flags)
    }

    #[test]
    fn o_endereco_temporario_fica_no_lugar_do_permanente() {
        let stable = Ipv6AddrFlags::default();
        let temporary = Ipv6AddrFlags {
            temporary: true,
            ..stable
        };
        let old = Ipv6AddrFlags {
            deprecated: true,
            ..temporary
        };
        let new = Ipv6AddrFlags {
            tentative: true,
            ..stable
        };
        let shown = |list: &[(Subnet, Ipv6AddrFlags)]| {
            let shown = outward(list).into_iter();
            shown.map(|s| s.address.to_string()).collect::<Vec<_>>()
        };
        // Como o Windows os mostra, com prefixos diferentes na mesma rede.
        let both = [
            at("2001:db8:1::1", 64, stable),
            at("2001:db8:1::aaaa", 128, temporary),
            at("2001:db8:1::bbbb", 128, old),
            at("2001:db8:2::1", 64, stable),
            at("2001:db8:2::2", 64, new),
        ];
        assert_eq!(shown(&both), ["2001:db8:1::aaaa", "2001:db8:2::1"]);
        // Um temporário vencido não esconde o permanente: sem este, não sobraria nenhum.
        assert_eq!(
            shown(&[both[0], both[2]]),
            ["2001:db8:1::1"],
            "sobrou sem endereço"
        );
    }
}
