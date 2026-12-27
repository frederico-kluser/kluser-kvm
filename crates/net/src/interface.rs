use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use kkvm_transport::{Fence, Subnet};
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
        let mut found: Vec<_> = netdev::get_interfaces()
            .iter()
            .filter(|i| i.is_up() && i.is_running() && !i.is_loopback())
            .map(|i| Self {
                index: i.index,
                name: i.name.clone(),
                label: i.friendly_name.clone().unwrap_or_else(|| i.name.clone()),
                kind: kind_of(i),
                subnets: i
                    .ip_addrs_with_prefix()
                    .iter()
                    .map(|net| Subnet {
                        address: net.addr(),
                        prefix: net.prefix_len(),
                    })
                    .filter(is_usable)
                    .collect(),
            })
            .filter(|i| !i.subnets.is_empty())
            .collect();
        found.sort_by(|a, b| (a.kind, &a.label).cmp(&(b.kind, &b.label)));
        found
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
        let socket = self.socket(address, Type::DGRAM, Protocol::UDP)?;
        // Um limite menor do sistema não é erro.
        let _ = socket.set_recv_buffer_size(RECEIVE_BUFFER);
        let _ = socket.set_send_buffer_size(RECEIVE_BUFFER);
        socket.bind(&SocketAddr::new(address, 0).into())?;
        Ok(socket.into())
    }

    /// Soquete TCP que espera conexões nesta interface.
    pub fn listen(&self, address: IpAddr, port: u16) -> io::Result<std::net::TcpListener> {
        let socket = self.socket(address, Type::STREAM, Protocol::TCP)?;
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
        let socket = self.socket(address, Type::STREAM, Protocol::TCP)?;
        socket.bind(&SocketAddr::new(address, 0).into())?;
        Ok(socket.into())
    }

    fn socket(&self, address: IpAddr, kind: Type, protocol: Protocol) -> io::Result<Socket> {
        let domain = if address.is_ipv4() {
            Domain::IPV4
        } else {
            Domain::IPV6
        };
        let socket = Socket::new(domain, kind, Some(protocol))?;
        socket.set_nonblocking(true)?;
        if address.is_ipv4() {
            socket.set_ttl_v4(1)?;
        } else {
            socket.set_only_v6(true)?;
            socket.set_unicast_hops_v6(1)?;
        }
        self.pin(&socket, address)?;
        Ok(socket)
    }

    /// Impede que uma rota do sistema leve o tráfego por outra interface.
    ///
    /// O Windows já faz isso sozinho: um soquete ligado a um endereço só sai pela interface dele.
    #[cfg_attr(windows, expect(clippy::unnecessary_wraps, clippy::unused_self))]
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
