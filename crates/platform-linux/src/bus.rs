//! O que os portais e o logind têm em comum: um barramento D-Bus.

use std::time::Duration;

use zbus::connection::Builder;
use zbus::proxy::CacheProperties;
use zbus::{Connection, Proxy};

/// Uma resposta pode depender de o barramento iniciar o serviço.
const REPLY_LIMIT: Duration = Duration::from_secs(30);

/// Abre uma conexão só nossa.
pub(crate) async fn connect(address: &str) -> Option<Connection> {
    Builder::address(address)
        .method_timeout(REPLY_LIMIT)
        .build()
        .await
        .ok()
}

/// Um objeto remoto, com propriedades lidas na hora.
pub(crate) async fn object<'a>(
    bus: &Connection,
    service: &'a str,
    path: &'a str,
    interface: &'a str,
) -> Option<Proxy<'a>> {
    zbus::proxy::Builder::new(bus)
        .destination(service)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .ok()
}
