//! As redes do laboratório.
//!
//! ```text
//! a, c ── chave ── casa-a ── internet ── casa-b ── b
//!                               │
//!                            servidor
//! ```
//!
//! Os endereços públicos são os reservados para documentação, que não existem na internet de verdade.

use std::io::Write;
use std::process::{Command, Stdio};

pub const SERVER: &str = "203.0.113.10";
/// Endereço público de cada casa.
pub const HOMES: [&str; 2] = ["198.51.100.2", "192.0.2.2"];
/// Computador da casa A, e outro na mesma rede que ele.
pub const A: &str = "192.168.1.2";
pub const C: &str = "192.168.1.3";
/// Outro endereço livre na rede da casa A.
pub const SPARE: &str = "192.168.1.77";
const B: &str = "192.168.2.2";

/// Como o roteador de uma casa escolhe a porta pública de cada conversa.
#[derive(Clone, Copy, Debug)]
pub enum Nat {
    /// A mesma porta para qualquer destino, como na maioria das casas.
    Keeps,
    /// Uma porta sorteada por destino, como em muitas empresas e redes móveis.
    Symmetric,
}

/// O que o firewall da casa barra na saída, sem avisar.
#[derive(Clone, Copy, Debug)]
pub enum Block {
    Nothing,
    Udp,
    /// Só passa TCP para a porta 443.
    AllButWeb,
    Everything,
}

/// Executa um programa e devolve o que ele escreveu.
pub fn call(program: &str, arguments: &[&str], input: &str) -> Result<String, String> {
    let failed = |e: &dyn std::fmt::Display| format!("{program} {}: {e}", arguments.join(" "));
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(&e))?;
    let mut stdin = child.stdin.take().expect("entrada");
    stdin.write_all(input.as_bytes()).map_err(|e| failed(&e))?;
    drop(stdin);
    let output = child.wait_with_output().map_err(|e| failed(&e))?;
    if !output.status.success() {
        return Err(failed(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Executa cada linha como um comando `ip`.
pub fn ip(lines: &str) -> Result<(), String> {
    for line in lines.lines().map(str::trim).filter(|l| !l.is_empty()) {
        call("ip", &line.split(' ').collect::<Vec<_>>(), "")?;
    }
    Ok(())
}

/// Troca todas as regras do firewall de um espaço.
pub fn rules(space: &str, rules: &str) -> Result<(), String> {
    let rules = format!("flush ruleset\n{rules}");
    call("ip", &["netns", "exec", space, "nft", "-f", "-"], &rules).map(drop)
}

/// Pacotes contados por um contador do firewall.
pub fn count(space: &str, counter: &str) -> Result<u64, String> {
    let words = ["netns", "exec", space, "nft", "list", "counter"];
    let words = [&words[..], &counter.split(' ').collect::<Vec<_>>()].concat();
    let text = call("ip", &words, "")?;
    let mut words = text.split_whitespace().skip_while(|w| *w != "packets");
    let packets = words.nth(1).and_then(|n| n.parse().ok());
    packets.ok_or_else(|| format!("contador ilegível: {text}"))
}

/// Muda uma opção da rede de um espaço.
fn tune(space: &str, option: &str) -> Result<(), String> {
    let words = ["netns", "exec", space, "sysctl", "-qw", option];
    call("ip", &words, "").map(drop)
}

/// Liga tudo. O espaço de fora precisa estar vazio.
pub fn build() -> Result<(), String> {
    for space in [
        "internet", "servidor", "casa-a", "casa-b", "chave", "a", "b", "c",
    ] {
        ip(&format!("netns add {space}"))?;
        // Só IPv4: com IPv6 não haveria NAT a atravessar. Uma cena o liga.
        tune(space, "net.ipv6.conf.all.disable_ipv6=1")?;
        ip(&format!("-n {space} link set dev lo up"))?;
    }
    for router in ["internet", "casa-a", "casa-b"] {
        tune(router, "net.ipv4.ip_forward=1")?;
    }
    let [home_a, home_b] = HOMES;
    // Os endereços físicos são fixos, para o firewall da chave saber quem é quem.
    ip(&format!(
        "link add servidor netns internet type veth peer name fora netns servidor
        link add casa-a netns internet type veth peer name fora netns casa-a
        link add casa-b netns internet type veth peer name fora netns casa-b
        link add dentro netns casa-a type veth peer name casa netns chave
        link add placa address {MAC_A} netns a type veth peer name a netns chave
        link add placa address {MAC_C} netns c type veth peer name c netns chave
        link add dentro netns casa-b type veth peer name placa netns b
        -n chave link add ponte type bridge
        -n chave link set dev casa master ponte up
        -n chave link set dev a master ponte up
        -n chave link set dev c master ponte up
        -n chave link set dev ponte up
        -n internet addr add 203.0.113.1/24 dev servidor
        -n internet addr add 198.51.100.1/24 dev casa-a
        -n internet addr add 192.0.2.1/24 dev casa-b
        -n servidor addr add {SERVER}/24 dev fora
        -n casa-a addr add {home_a}/24 dev fora
        -n casa-b addr add {home_b}/24 dev fora
        -n casa-a addr add 192.168.1.1/24 dev dentro
        -n casa-b addr add 192.168.2.1/24 dev dentro
        -n a addr add {A}/24 dev placa
        -n c addr add {C}/24 dev placa
        -n b addr add {B}/24 dev placa
        -n internet link set dev servidor up
        -n internet link set dev casa-a up
        -n internet link set dev casa-b up
        -n servidor link set dev fora up
        -n casa-a link set dev fora up
        -n casa-b link set dev fora up
        -n casa-a link set dev dentro up
        -n casa-b link set dev dentro up
        -n a link set dev placa up
        -n b link set dev placa up
        -n c link set dev placa up
        -n servidor route add default via 203.0.113.1
        -n casa-a route add default via 198.51.100.1
        -n casa-b route add default via 192.0.2.1
        -n a route add default via 192.168.1.1
        -n b route add default via 192.168.2.1
        -n c route add default via 192.168.1.1"
    ))?;
    // De uma casa à outra sem passar pelo servidor.
    rules(
        "internet",
        &format!(
            "table ip conta {{
                counter ida {{}}
                counter volta {{}}
                chain passagem {{
                    type filter hook forward priority filter; policy accept;
                    ip saddr {home_a} ip daddr {home_b} counter name ida
                    ip saddr {home_b} ip daddr {home_a} counter name volta
                }}
            }}"
        ),
    )?;
    // De um computador ao outro na mesma rede, qualquer que seja o protocolo.
    rules(
        "chave",
        &format!(
            "table bridge conta {{
                counter vizinhos {{}}
                chain passagem {{
                    type filter hook forward priority filter; policy accept;
                    ether saddr {MAC_A} ether daddr {MAC_C} counter name vizinhos
                    ether saddr {MAC_C} ether daddr {MAC_A} counter name vizinhos
                }}
            }}"
        ),
    )
}

/// Dá a cada computador das duas casas um endereço IPv6 da internet, ou volta a ter só IPv4.
pub fn ipv6(on: bool) -> Result<(), String> {
    for space in ["internet", "casa-a", "casa-b", "a", "b"] {
        let off = u8::from(!on);
        tune(space, &format!("net.ipv6.conf.all.disable_ipv6={off}"))?;
    }
    if !on {
        // Os endereços e as rotas saem junto.
        return Ok(());
    }
    for router in ["internet", "casa-a", "casa-b"] {
        tune(router, "net.ipv6.conf.all.forwarding=1")?;
    }
    ip("-n internet addr add 2001:db8:a::1/64 dev casa-a nodad
        -n internet addr add 2001:db8:b::1/64 dev casa-b nodad
        -n casa-a addr add 2001:db8:a::2/64 dev fora nodad
        -n casa-b addr add 2001:db8:b::2/64 dev fora nodad
        -n casa-a addr add 2001:db8:a1::1/64 dev dentro nodad
        -n casa-b addr add 2001:db8:b1::1/64 dev dentro nodad
        -n a addr add 2001:db8:a1::2/64 dev placa nodad
        -n b addr add 2001:db8:b1::2/64 dev placa nodad
        -n internet route add 2001:db8:a1::/64 via 2001:db8:a::2
        -n internet route add 2001:db8:b1::/64 via 2001:db8:b::2
        -n casa-a route add default via 2001:db8:a::1
        -n casa-b route add default via 2001:db8:b::1
        -n a route add default via 2001:db8:a1::1
        -n b route add default via 2001:db8:b1::1")
}

const MAC_A: &str = "02:00:00:00:01:02";
const MAC_C: &str = "02:00:00:00:01:03";

/// Põe em uma casa o NAT e o firewall da cena. O que ninguém de dentro pediu não entra.
pub fn home(space: &str, nat: Nat, block: Block) -> Result<(), String> {
    let nat = match nat {
        Nat::Keeps => "",
        Nat::Symmetric => "fully-random",
    };
    let block = match block {
        Block::Nothing => "",
        Block::Udp => "meta l4proto udp drop",
        Block::AllButWeb => "meta l4proto udp drop\n ct direction original tcp dport != 443 drop",
        Block::Everything => "meta l4proto { tcp, udp } drop",
    };
    // O NAT é só do IPv4. O firewall é dos dois.
    rules(
        space,
        &format!(
            "table ip casa {{
                chain saida {{
                    type nat hook postrouting priority srcnat;
                    oifname \"fora\" masquerade {nat}
                }}
            }}
            table inet firewall {{
                chain roteador {{
                    type filter hook input priority filter; policy drop;
                    iifname {{ \"lo\", \"dentro\" }} accept
                    ct state established,related accept
                    icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert }} accept
                }}
                chain passagem {{
                    type filter hook forward priority filter; policy drop;
                    {block}
                    ct state established,related accept
                    iifname \"dentro\" accept
                }}
            }}"
        ),
    )
}
