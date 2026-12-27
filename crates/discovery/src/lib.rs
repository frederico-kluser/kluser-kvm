//! Descoberta na rede local.
//!
//! Quem recebe se anuncia por mDNS **somente** na interface escolhida, por no máximo [`LIFETIME`] e só
//! depois de uma ação da pessoa. Quem controla escuta os anúncios.
//!
//! Um anúncio é só uma pista de endereço. Ele não traz chave, nome da máquina, usuário nem número de
//! série, e os identificadores são sorteados a cada vez, então dois anúncios do mesmo computador não se
//! ligam um ao outro. Quem está lá de fato é provado depois, em `kkvm-lan-signaling`.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use data_encoding::HEXLOWER;
use kkvm_identity::random;
use kkvm_net::{Interface, Kind};
use kkvm_pairing::clean_nickname;
use mdns_sd::{
    IfKind, Receiver, ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo,
    instance_name_unescaped,
};
use tokio::task::JoinHandle;

/// Nome do serviço.
pub const SERVICE: &str = "_kluser-kvm._tcp.local.";

/// Duração máxima de um anúncio. Para continuar visível, a pessoa pede de novo.
pub const LIFETIME: Duration = Duration::from_secs(120);

/// Versão do que é anunciado.
const PROTOCOL: &str = "1";

/// Computadores mostrados ao mesmo tempo, e endereços de cada um. Uma rede hostil pode anunciar à vontade.
const MAX_FOUND: usize = 64;
const MAX_ADDRESSES: usize = 4;

/// O sistema não deixou anunciar ou procurar.
#[derive(Debug)]
pub struct DiscoveryError(mdns_sd::Error);

impl std::fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Não foi possível usar a descoberta na rede. Digite o endereço do outro computador. ({})",
            self.0
        )
    }
}

impl std::error::Error for DiscoveryError {}

impl From<mdns_sd::Error> for DiscoveryError {
    fn from(error: mdns_sd::Error) -> Self {
        Self(error)
    }
}

/// Serviço de mDNS que só usa a interface escolhida.
fn daemon_on(interface: &Interface) -> Result<ServiceDaemon, mdns_sd::Error> {
    let daemon = ServiceDaemon::new()?;
    daemon.disable_interface(IfKind::All)?;
    if interface.kind == Kind::Loopback {
        daemon.enable_interface(IfKind::LoopbackV4)?;
    } else {
        daemon.enable_interface(vec![
            IfKind::IndexV4(interface.index),
            IfKind::IndexV6(interface.index),
        ])?;
    }
    Ok(daemon)
}

/// Anúncio no ar. Termina sozinho em [`LIFETIME`], ou ao ser solto.
pub struct Announcement {
    daemon: ServiceDaemon,
    instance: String,
    expiry: JoinHandle<()>,
}

impl Announcement {
    /// Anuncia que este computador recebe em `port`. `name` é o que a pessoa escolheu mostrar.
    pub fn start(
        interface: &Interface,
        name: &str,
        port: u16,
        pairing: bool,
    ) -> Result<Self, DiscoveryError> {
        let daemon = daemon_on(interface)?;
        let instance = HEXLOWER.encode(&random::<8>());
        let host = format!("{}.local.", HEXLOWER.encode(&random::<8>()));
        let addresses: Vec<IpAddr> = interface.subnets.iter().map(|s| s.address).collect();
        let name = clean_nickname(name).unwrap_or_default();
        let details = [
            ("v", PROTOCOL),
            ("n", name.as_str()),
            ("p", if pairing { "1" } else { "0" }),
        ];
        let mut info = ServiceInfo::new(
            SERVICE,
            &instance,
            &host,
            &addresses[..],
            port,
            &details[..],
        )?;
        // Com 64 bits sorteados não há conflito de nomes a procurar.
        info.set_requires_probe(false);
        // Se a despedida se perder, o anúncio some dos outros computadores no mesmo prazo.
        info.set_host_ttl(LIFETIME.as_secs() as u32)?;
        info.set_other_ttl(LIFETIME.as_secs() as u32)?;
        daemon.register(info)?;
        let ending = daemon.clone();
        let expiry = tokio::spawn(async move {
            tokio::time::sleep(LIFETIME).await;
            let _ = ending.shutdown();
        });
        Ok(Self {
            daemon,
            instance,
            expiry,
        })
    }

    /// Identificador sorteado deste anúncio.
    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// Encerra e espera a despedida sair. Serve para quando o programa vai terminar em seguida.
    pub async fn stop(self) {
        if let Ok(done) = self.daemon.shutdown() {
            let _ = tokio::time::timeout(Duration::from_millis(300), done.recv_async()).await;
        }
    }
}

impl Drop for Announcement {
    fn drop(&mut self) {
        self.expiry.abort();
        let _ = self.daemon.shutdown();
    }
}

/// Computador que se anunciou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Identificador do anúncio. Distingue dois computadores com o mesmo nome.
    pub instance: String,
    /// Nome anunciado. Não prova nada: qualquer um pode anunciar qualquer nome.
    pub name: String,
    /// Se está aceitando novos pareamentos.
    pub pairing: bool,
    /// Se fala a mesma versão deste programa.
    pub compatible: bool,
    /// Endereços alcançáveis pela interface escolhida, os IPv4 primeiro.
    pub addresses: Vec<SocketAddr>,
}

/// O que mudou na rede.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sighting {
    /// Apareceu ou mudou.
    Found(Found),
    /// O anúncio com este identificador acabou.
    Lost(String),
}

/// Procura em andamento. Soltar termina.
pub struct Browser {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    interface: Interface,
    known: HashSet<String>,
}

impl Browser {
    /// Começa a procurar pela interface escolhida.
    pub fn start(interface: &Interface) -> Result<Self, DiscoveryError> {
        let daemon = daemon_on(interface)?;
        let events = daemon.browse(SERVICE)?;
        Ok(Self {
            daemon,
            events,
            interface: interface.clone(),
            known: HashSet::new(),
        })
    }

    /// Próxima mudança. Pode ser cancelada sem perder nada.
    pub async fn next(&mut self) -> Sighting {
        loop {
            match self.events.recv_async().await {
                Ok(ServiceEvent::ServiceResolved(service)) => {
                    if let Some(found) = self.read(&service) {
                        return Sighting::Found(found);
                    }
                }
                Ok(ServiceEvent::ServiceRemoved(_, name)) => {
                    let instance = instance_name_unescaped(&name);
                    if self.known.remove(&instance) {
                        return Sighting::Lost(instance);
                    }
                }
                Ok(_) => {}
                // O serviço parou: nada mais vai aparecer.
                Err(_) => std::future::pending().await,
            }
        }
    }

    fn read(&mut self, service: &ResolvedService) -> Option<Found> {
        let instance = instance_name_unescaped(&service.fullname);
        let detail = |key| service.txt_properties.get_property_val_str(key);
        let fence = self.interface.fence();
        let mut addresses: Vec<_> = service
            .addresses
            .iter()
            .map(|ip| SocketAddr::new(ip.to_ip_addr(), service.port))
            .filter(|address| fence.allows(*address))
            .collect();
        addresses.sort();
        addresses.truncate(MAX_ADDRESSES);
        let full = self.known.len() >= MAX_FOUND && !self.known.contains(&instance);
        if addresses.is_empty() || full {
            return None;
        }
        self.known.insert(instance.clone());
        Some(Found {
            instance,
            name: detail("n")
                .and_then(clean_nickname)
                .unwrap_or_else(|| "Computador".into()),
            pairing: detail("p") == Some("1"),
            compatible: detail("v") == Some(PROTOCOL),
            addresses,
        })
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

/// Como cada sistema diz que não deixa este programa falar com a rede local.
///
/// Sem a permissão “Rede local”, o macOS responde que o destino é inalcançável. Nos outros sistemas essa
/// resposta só fala da rota, e uma regra de firewall aparece como permissão negada.
const REFUSALS: &[io::ErrorKind] = if cfg!(target_os = "macos") {
    &[
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::HostUnreachable,
    ]
} else {
    &[io::ErrorKind::PermissionDenied]
};

/// Se o próprio sistema impede este programa de falar com a rede local. Serve para dizer à pessoa onde está
/// o problema quando ninguém aparece.
pub fn is_blocked(interface: &Interface) -> bool {
    interface.subnets.iter().any(|subnet| {
        let IpAddr::V4(address) = subnet.address else {
            return false;
        };
        let ask = || {
            let socket = interface.udp(subnet.address)?;
            socket2::SockRef::from(&socket).set_multicast_if_v4(&address)?;
            socket.send_to(
                &question(),
                (Ipv4Addr::new(224, 0, 0, 251), mdns_sd::MDNS_PORT),
            )
        };
        ask().is_err_and(|e| REFUSALS.contains(&e.kind()))
    })
}

/// Pergunta mDNS por [`SERVICE`], a mesma que uma procura faz.
fn question() -> Vec<u8> {
    let mut packet = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in SERVICE.trim_end_matches('.').split('.') {
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    // Fim do nome, tipo PTR, classe IN.
    packet.extend_from_slice(&[0, 0, 12, 0, 1]);
    packet
}
