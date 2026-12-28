use std::net::{IpAddr, SocketAddr};

/// Rede diretamente ligada a uma interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subnet {
    /// Endereço desta máquina nela.
    pub address: IpAddr,
    /// Tamanho do prefixo.
    pub prefix: u8,
}

impl Subnet {
    /// Se o endereço está na mesma rede.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.address, ip) {
            (IpAddr::V4(a), IpAddr::V4(b)) if self.prefix <= 32 => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                a.to_bits() & mask == b.to_bits() & mask
            }
            (IpAddr::V6(a), IpAddr::V6(b)) if self.prefix <= 128 => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                a.to_bits() & mask == b.to_bits() & mask
            }
            _ => false,
        }
    }

    /// Endereço de rede ou de difusão, que não são de nenhuma máquina.
    fn is_reserved(&self, ip: IpAddr) -> bool {
        let IpAddr::V4(b) = ip else {
            return false;
        };
        if self.prefix >= 31 {
            return false;
        }
        let host = u32::MAX >> self.prefix;
        let bits = b.to_bits() & host;
        bits == 0 || bits == host
    }
}

/// Quais endereços uma conexão pode tocar.
///
/// A regra vale para candidatos recebidos, para a origem do que chega e para o destino do que sai.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fence {
    /// Somente as redes diretamente ligadas à interface escolhida.
    Lan(Vec<Subnet>),
    /// Somente este computador, para ensaios.
    Loopback,
    /// Internet, sem endereços que não fazem sentido como par.
    Open,
    /// Somente endereços que o par reservou em um relay e assinou, entre os que a outra cerca permite.
    Relayed(Box<Fence>),
}

/// Portas abaixo desta são de serviços do sistema. Um par nunca as usa, e aceitá-las permitiria
/// apontar o tráfego de verificação para um serviço de terceiros.
const FIRST_PORT: u16 = 1024;

impl Fence {
    /// Se um par pode estar neste endereço.
    pub fn allows(&self, address: SocketAddr) -> bool {
        let ip = address.ip().to_canonical();
        if address.port() < FIRST_PORT {
            return false;
        }
        match self {
            Self::Lan(subnets) => {
                is_routable(ip)
                    && subnets
                        .iter()
                        .any(|s| s.contains(ip) && !s.is_reserved(ip) && s.address != ip)
            }
            Self::Loopback => ip.is_loopback(),
            Self::Open => is_routable(ip),
            Self::Relayed(within) => within.allows(address),
        }
    }

    /// Se só os endereços de relay do par servem.
    pub(crate) fn wants_relay(&self) -> bool {
        matches!(self, Self::Relayed(_))
    }
}

/// Se pode ser de outra máquina.
fn is_routable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || ip.is_broadcast()
                || ip.octets()[0] == 0)
        }
        IpAddr::V6(ip) => {
            // Endereços de enlace pedem o índice da interface, que uma descrição não transporta.
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unicast_link_local())
        }
    }
}
