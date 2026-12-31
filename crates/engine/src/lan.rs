//! O que este computador mostra e vê na rede local.

use std::future::pending;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use kkvm_discovery::{Announcement, Browser, Found, LIFETIME, Sighting};
use kkvm_identity::Identity;
use kkvm_lan_signaling::{Admission, Client, Host, LanError, Request};
use kkvm_net::Interface;
use kkvm_pairing::TrustStore;
use kkvm_session::PeerId;

use crate::Failure;
use crate::tasks::Task;
use crate::view::{Computer, Receiving, Standing};

/// A recepção pode ser temporária, renovada para pares ou silenciosa por código.
pub(crate) struct Reception {
    host: Host,
    interface: Interface,
    admission: Admission,
    announcement: Option<Announcement>,
    pub pairing: bool,
    persistent: bool,
    /// Prazo para fechar ou renovar o anúncio. A escuta por código não tem anúncio nem prazo.
    pub due: Option<Instant>,
}

impl Reception {
    /// Abre a porta só para os pares, sem anunciar.
    pub fn open(
        interface: &Interface,
        port: u16,
        me: &Identity,
        peers: &TrustStore,
    ) -> Result<Self, Failure> {
        let admission = Admission::only(peers.iter().map(|p| p.id));
        let host = Host::open(interface, port, me, admission.clone())
            .map_err(|e| Failure::Other(format!("Não foi possível abrir a recepção: {e}.")))?;
        Ok(Self {
            host,
            interface: interface.clone(),
            admission,
            announcement: None,
            pairing: false,
            persistent: false,
            due: Some(Instant::now() + LIFETIME),
        })
    }

    /// Recomeça o prazo.
    pub fn renew(&mut self, pairing: bool, persistent: bool) {
        self.admission.set_pairing(pairing);
        self.pairing = pairing;
        self.persistent = persistent;
        self.due = Some(Instant::now() + LIFETIME);
    }

    /// Mantém a porta, mas retira qualquer anúncio de uma recepção anterior.
    pub fn listen_by_code(&mut self) {
        self.announcement = None;
        self.admission.set_pairing(true);
        self.pairing = true;
        self.persistent = false;
        self.due = None;
    }

    pub fn by_code(&self) -> bool {
        self.due.is_none()
    }

    /// Continua valendo só para quem já foi pareado.
    pub fn close_to_strangers(&mut self) {
        if self.by_code() {
            return;
        }
        self.admission.set_pairing(false);
        self.pairing = false;
    }

    /// Anuncia, no lugar do anúncio anterior.
    pub fn announce(&mut self, nickname: &str) -> Result<(), Failure> {
        // Renomear ou terminar um pareamento também chama este método.
        if self.by_code() {
            return Ok(());
        }
        // Cada anúncio encerra por conta própria. Renove antes disso, sem trocar a porta
        // nem prorrogar o prazo de entrada de um desconhecido.
        if self.persistent && !self.pairing {
            self.due = Some(Instant::now() + LIFETIME * 3 / 4);
        }
        self.announcement = None;
        let port = self.host.addresses()[0].port();
        let announcement = Announcement::start(&self.interface, nickname, port, self.pairing)?;
        self.announcement = Some(announcement);
        Ok(())
    }

    /// Tira o anúncio, para quem quiser esperar a despedida sair.
    pub fn hide(&mut self) -> Option<Announcement> {
        self.announcement.take()
    }

    /// Se um anúncio visto na rede é este.
    pub fn is_at(&self, instance: &str) -> bool {
        let mine = self.announcement.as_ref().map(Announcement::instance);
        mine == Some(instance)
    }

    pub fn view(&self) -> Receiving {
        Receiving {
            addresses: self.addresses().to_vec(),
            pairing: self.pairing,
            until: self.due.filter(|_| self.pairing || !self.persistent),
        }
    }

    pub fn addresses(&self) -> &[SocketAddr] {
        self.host.addresses()
    }

    pub fn interface(&self) -> &Interface {
        &self.interface
    }

    /// Atualiza quem pode falar com este computador.
    pub fn trust(&self, peers: &TrustStore) {
        self.admission.set_peers(peers.iter().map(|p| p.id));
    }
}

/// Próximo pedido de outro computador.
pub(crate) async fn request(reception: &mut Option<Reception>) -> Request {
    match reception {
        Some(reception) => match reception.host.next().await {
            Some(request) => request,
            None => pending().await,
        },
        None => pending().await,
    }
}

/// Identidade encontrada e endereço que respondeu à consulta.
pub(crate) type Identification = Result<(PeerId, SocketAddr), LanError>;

/// Quem é um computador anunciado.
enum Who {
    /// Perguntando.
    Asking,
    /// Provou ter esta chave.
    Proved(PeerId, SocketAddr),
    /// Anunciou e não respondeu.
    Silent(LanError),
}

/// Computador a mostrar, anunciado ou procurado pelo endereço.
pub(crate) struct Spotted {
    found: Found,
    who: Who,
    /// Pergunta em andamento, que termina se o anúncio sumir.
    _asking: Option<Task>,
}

impl Spotted {
    fn identified(&mut self, who: Identification) {
        self.who = match who {
            Ok((peer, address)) if self.found.addresses.contains(&address) => {
                Who::Proved(peer, address)
            }
            // Resposta atrasada de um anúncio que já mudou.
            Ok(_) => return,
            Err(error) => Who::Silent(error),
        };
    }

    fn is(&self, peer: &PeerId) -> bool {
        matches!(&self.who, Who::Proved(id, _) if id == peer)
    }

    /// Parear usa só o primeiro endereço. Para convidar, os demais continuam como alternativas.
    /// Preserve a ordem do anúncio original para reconhecer anúncios repetidos.
    fn addresses(&self) -> impl Iterator<Item = SocketAddr> {
        let first = match self.who {
            Who::Proved(_, address) => Some(address),
            _ => None,
        };
        let others = self.found.addresses.iter().copied();
        let rest = others.filter(move |a| Some(*a) != first);
        first.into_iter().chain(rest)
    }
}

/// Intervalo entre perguntas a um endereço digitado.
const RECHECK: Duration = Duration::from_secs(3);

/// Computador procurado pelo endereço. Sem um anúncio que avise quando ele para de receber, só perguntando de
/// novo se sabe.
pub(crate) struct Typed {
    address: SocketAddr,
    spotted: Spotted,
    /// Quando perguntar de novo. Nunca, enquanto ele não provar quem é.
    again: Option<Instant>,
}

impl Typed {
    pub fn new(address: SocketAddr, asking: Task) -> Self {
        Self {
            address,
            spotted: Spotted {
                found: Found {
                    instance: String::new(),
                    name: address.to_string(),
                    // Só tentando se sabe.
                    pairing: true,
                    compatible: true,
                    addresses: vec![address],
                },
                who: Who::Asking,
                _asking: Some(asking),
            },
            again: None,
        }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn spotted(&self) -> &Spotted {
        &self.spotted
    }

    /// Se já é hora de conferir se continua lá.
    pub fn is_due(&self) -> bool {
        self.again.is_some_and(|again| Instant::now() >= again)
    }

    /// Confere sem mudar o que está na tela.
    pub fn recheck(&mut self, asking: Task) {
        self.again = None;
        self.spotted._asking = Some(asking);
    }

    /// Anota a resposta. Devolve falso se quem estava lá não está mais.
    pub fn answered(&mut self, who: Identification) -> bool {
        if who.is_err() && matches!(self.spotted.who, Who::Proved(..)) {
            return false;
        }
        self.again = who.is_ok().then(|| Instant::now() + RECHECK);
        self.spotted.identified(who);
        true
    }
}

/// Procura em andamento.
pub(crate) struct Search {
    browser: Browser,
    interface: Interface,
    spotted: Vec<Spotted>,
}

impl Search {
    pub fn start(interface: &Interface) -> Result<Self, Failure> {
        Ok(Self {
            browser: Browser::start(interface)?,
            interface: interface.clone(),
            spotted: Vec::new(),
        })
    }

    pub fn interface(&self) -> &Interface {
        &self.interface
    }

    /// Anota o que mudou. `ask` começa a perguntar quem está em uma lista de endereços.
    pub fn note(&mut self, sighting: Sighting, ask: impl FnOnce(&Found) -> Task) {
        match sighting {
            Sighting::Lost(instance) => self.spotted.retain(|s| s.found.instance != instance),
            Sighting::Found(found) => {
                let known = self
                    .spotted
                    .iter_mut()
                    .find(|s| s.found.instance == found.instance);
                if let Some(spotted) = known
                    && spotted.found.addresses == found.addresses
                {
                    // Só o nome ou o modo mudou. Quem está lá é o mesmo.
                    spotted.found = found;
                    return;
                }
                self.spotted.retain(|s| s.found.instance != found.instance);
                let asking = found.compatible.then(|| ask(&found));
                self.spotted.push(Spotted {
                    found,
                    who: Who::Asking,
                    _asking: asking,
                });
            }
        }
    }

    pub fn identified(&mut self, instance: &str, who: Identification) {
        let mut spotted = self.spotted.iter_mut();
        if let Some(spotted) = spotted.find(|s| s.found.instance == instance) {
            spotted.identified(who);
        }
    }

    pub fn spotted(&self) -> &[Spotted] {
        &self.spotted
    }
}

/// Próxima mudança na rede.
pub(crate) async fn sighting(search: &mut Option<Search>) -> Sighting {
    match search {
        Some(search) => search.browser.next().await,
        None => pending().await,
    }
}

/// Pergunta quem atende em algum destes endereços, sem dizer quem pergunta.
pub(crate) async fn identify(interface: Interface, addresses: Vec<SocketAddr>) -> Identification {
    let mut first = None;
    for address in addresses {
        match Client::identify(&interface, address).await {
            Ok(peer) => return Ok((peer, address)),
            Err(error) => first = first.or(Some(error)),
        }
    }
    Err(first.unwrap_or(LanError::NoAnswer))
}

/// Onde procurar um par: onde foi visto agora ou, se não foi, no último endereço conhecido.
pub(crate) fn addresses_of(
    peer: &PeerId,
    peers: &TrustStore,
    spotted: &[&Spotted],
) -> Vec<SocketAddr> {
    let mut addresses = Vec::new();
    let seen = spotted.iter().filter(|s| s.is(peer));
    for address in seen.flat_map(|s| s.addresses()) {
        // Procurado pelo endereço e também anunciado.
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    if addresses.is_empty() {
        addresses.extend(peers.get(peer).and_then(|p| p.hint));
    }
    addresses
}

/// Lista para a tela: primeiro os pareados, depois quem mais apareceu.
pub(crate) fn computers(me: &PeerId, peers: &TrustStore, spotted: &[&Spotted]) -> Vec<Computer> {
    let known = peers.iter().map(|peer| {
        let seen = spotted.iter().find(|s| s.is(&peer.id));
        Computer {
            peer: Some(peer.id),
            nickname: peer.nickname.clone(),
            short_id: Some(kkvm_pairing::short_id(&peer.id)),
            address: seen.and_then(|s| s.addresses().next()).or(peer.hint),
            standing: match seen {
                Some(_) => Standing::Available,
                None => Standing::Known,
            },
        }
    });
    let others = spotted.iter().enumerate().filter_map(|(n, s)| {
        let standing = match &s.who {
            _ if !s.found.compatible => Standing::Incompatible,
            Who::Asking => Standing::Checking,
            Who::Silent(error) => Standing::Silent(*error),
            // Este próprio computador, ou um par que já está na lista.
            Who::Proved(id, _) if id == me || peers.get(id).is_some() => return None,
            // Procurado pelo endereço e também anunciado.
            Who::Proved(id, _) if spotted[..n].iter().any(|s| s.is(id)) => return None,
            Who::Proved(..) => Standing::Stranger(s.found.pairing),
        };
        Some(Computer {
            peer: None,
            nickname: s.found.name.clone(),
            short_id: None,
            address: s.addresses().next(),
            standing,
        })
    });
    known.chain(others).collect()
}

/// Se uma interface em uso ainda existe com algum dos endereços `used`.
pub(crate) fn still_there(
    interface: &Interface,
    used: impl IntoIterator<Item = IpAddr>,
    now: &[Interface],
) -> bool {
    let current = now.iter().find(|i| i.name == interface.name);
    current.is_some_and(|current| {
        used.into_iter()
            .any(|ip| current.subnets.iter().any(|s| s.address == ip))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pareamento_e_convite_preferem_o_endereco_que_respondeu() {
        let interface = Interface::loopback();
        let remote = Identity::ephemeral();
        let host = Host::open(&interface, 0, &remote, Admission::default()).unwrap();
        let reachable = host.addresses()[0];
        // A interface de ensaio só tem IPv4. O primeiro endereço não pode responder.
        let unreachable = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, reachable.port()));
        let mut spotted = Spotted {
            found: Found {
                instance: "anúncio".into(),
                name: "Sala".into(),
                pairing: true,
                compatible: true,
                addresses: vec![unreachable, reachable],
            },
            who: Who::Asking,
            _asking: None,
        };
        let answer = identify(interface, spotted.found.addresses.clone()).await;
        spotted.identified(answer);
        let me = Identity::ephemeral().id();
        let peers = TrustStore::in_memory(me);
        let list = computers(&me, &peers, &[&spotted]);
        assert_eq!(list[0].standing, Standing::Stranger(true));
        assert_eq!(list[0].address, Some(reachable));
        assert_eq!(
            addresses_of(&remote.id(), &peers, &[&spotted]),
            [reachable, unreachable]
        );
        assert_eq!(spotted.found.addresses, [unreachable, reachable]);
    }
}
