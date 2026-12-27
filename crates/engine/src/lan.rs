//! O que este computador mostra e vê na rede local.

use std::future::pending;
use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

use kkvm_discovery::{Announcement, Browser, Found, LIFETIME, Sighting};
use kkvm_identity::Identity;
use kkvm_lan_signaling::{Admission, Client, Host, LanError, Request};
use kkvm_net::Interface;
use kkvm_pairing::TrustStore;
use kkvm_session::PeerId;

use crate::Failure;
use crate::tasks::Task;
use crate::view::{Computer, Receiving, Standing};

/// Recepção aberta: porta e anúncio, por tempo limitado.
pub(crate) struct Reception {
    host: Host,
    interface: Interface,
    admission: Admission,
    announcement: Option<Announcement>,
    pub pairing: bool,
    pub until: Instant,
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
            until: Instant::now() + LIFETIME,
        })
    }

    /// Recomeça o prazo.
    pub fn renew(&mut self, pairing: bool) {
        self.admission.set_pairing(pairing);
        self.pairing = pairing;
        self.until = Instant::now() + LIFETIME;
    }

    /// Continua valendo só para quem já foi pareado.
    pub fn close_to_strangers(&mut self) {
        self.admission.set_pairing(false);
        self.pairing = false;
    }

    /// Anuncia, no lugar do anúncio anterior.
    pub fn announce(&mut self, nickname: &str) -> Result<(), Failure> {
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
            until: self.until,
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

/// Quem é um computador anunciado.
enum Who {
    /// Perguntando.
    Asking,
    /// Provou ter esta chave.
    Proved(PeerId),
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
    /// Procurado pelo endereço. Sem anúncio, só tentando se sabe se ele aceita parear.
    pub fn typed(address: SocketAddr, asking: Task) -> Self {
        Self {
            found: Found {
                instance: String::new(),
                name: address.to_string(),
                pairing: true,
                compatible: true,
                addresses: vec![address],
            },
            who: Who::Asking,
            _asking: Some(asking),
        }
    }

    pub fn is_at(&self, address: SocketAddr) -> bool {
        self.found.addresses == [address]
    }

    pub fn identified(&mut self, who: Result<PeerId, LanError>) {
        self.who = match who {
            Ok(peer) => Who::Proved(peer),
            Err(error) => Who::Silent(error),
        };
    }

    fn is(&self, peer: &PeerId) -> bool {
        matches!(&self.who, Who::Proved(id) if id == peer)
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

    pub fn identified(&mut self, instance: &str, who: Result<PeerId, LanError>) {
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
pub(crate) async fn identify(
    interface: Interface,
    addresses: Vec<SocketAddr>,
) -> Result<PeerId, LanError> {
    let mut first = None;
    for address in addresses {
        match Client::identify(&interface, address).await {
            Ok(peer) => return Ok(peer),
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
    match spotted.iter().find(|s| s.is(peer)) {
        Some(spotted) => spotted.found.addresses.clone(),
        None => peers.get(peer).and_then(|p| p.hint).into_iter().collect(),
    }
}

/// Lista para a tela: primeiro os pareados, depois quem mais apareceu.
pub(crate) fn computers(me: &PeerId, peers: &TrustStore, spotted: &[&Spotted]) -> Vec<Computer> {
    let known = peers.iter().map(|peer| {
        let seen = spotted.iter().find(|s| s.is(&peer.id));
        Computer {
            peer: Some(peer.id),
            nickname: peer.nickname.clone(),
            short_id: Some(kkvm_pairing::short_id(&peer.id)),
            address: seen
                .and_then(|s| s.found.addresses.first().copied())
                .or(peer.hint),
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
            Who::Proved(id) if id == me || peers.get(id).is_some() => return None,
            // Procurado pelo endereço e também anunciado.
            Who::Proved(id) if spotted[..n].iter().any(|s| s.is(id)) => return None,
            Who::Proved(_) => Standing::Stranger(s.found.pairing),
        };
        Some(Computer {
            peer: None,
            nickname: s.found.name.clone(),
            short_id: None,
            address: s.found.addresses.first().copied(),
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
